use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use image::ImageFormat;
use tar::{Archive as TarArchive, Builder as TarBuilder};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

use crate::formats::{
    FileCategory, classify, ext_lower, extract_rtf_text, markdown_to_html, parse_doc,
    parse_docx, parse_epub, parse_fb2, parse_spreadsheet, rows_to_delimited, write_minimal_xlsx,
};
use crate::win_shell::find_ffmpeg;

pub fn unique_output_path(input: &Path, target_ext: &str, explicit_out: Option<&Path>) -> PathBuf {
    if let Some(out) = explicit_out {
        return out.to_path_buf();
    }
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");

    if target_ext == "extract" {
        let mut cand = parent.join(stem);
        let mut idx = 1usize;
        while cand.exists() {
            cand = parent.join(format!("{stem} ({idx})"));
            idx += 1;
        }
        return cand;
    }

    let mut cand = parent.join(format!("{stem}.{target_ext}"));
    let mut idx = 1usize;
    while cand.exists() {
        cand = parent.join(format!("{stem} ({idx}).{target_ext}"));
        idx += 1;
    }
    cand
}

pub fn convert_file(
    input: &Path,
    target_ext: &str,
    explicit_out: Option<&Path>,
) -> Result<PathBuf, String> {
    if !input.exists() {
        return Err(format!("Файл не найден: {}", input.display()));
    }
    let target = target_ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let src_ext = ext_lower(input);
    let out_path = unique_output_path(input, &target, explicit_out);

    // 1. Archive packaging (any file or folder -> zip / tar.gz)
    if target == "zip" {
        pack_to_zip(input, &out_path)?;
        return Ok(out_path);
    }
    if target == "tar.gz" || target == "tgz" {
        pack_to_tar_gz(input, &out_path)?;
        return Ok(out_path);
    }
    if target == "extract" {
        extract_archive(input, &src_ext, &out_path)?;
        return Ok(out_path);
    }

    let src_cat = if input.is_dir() {
        FileCategory::Folder
    } else {
        classify(&src_ext)
    };

    // 2. Image -> Image
    if src_cat == FileCategory::Image && is_image_ext(&target) {
        convert_image(input, &target, &out_path)?;
        return Ok(out_path);
    }

    // 3. Video/Audio -> Audio/Video/GIF/WebP via FFmpeg
    if matches!(src_cat, FileCategory::Video | FileCategory::Audio)
        && is_media_target(&target)
    {
        convert_media_ffmpeg(input, &target, &out_path)?;
        return Ok(out_path);
    }

    // 4. Spreadsheet -> CSV / TSV / XLSX / JSON / HTML / MD
    if src_cat == FileCategory::Spreadsheet {
        let sheets = parse_spreadsheet(input, &src_ext)?;
        match target.as_str() {
            "csv" | "tsv" => {
                let delim = if target == "tsv" { '\t' } else { ',' };
                let rows = sheets.first().map(|s| s.rows.as_slice()).unwrap_or(&[]);
                let content = rows_to_delimited(rows, delim);
                fs::write(&out_path, content.as_bytes()).map_err(|e| e.to_string())?;
                return Ok(out_path);
            }
            "xlsx" => {
                write_minimal_xlsx(&out_path, &sheets)?;
                return Ok(out_path);
            }
            "json" => {
                let json = serde_json::to_string_pretty(&sheets).map_err(|e| e.to_string())?;
                fs::write(&out_path, json.as_bytes()).map_err(|e| e.to_string())?;
                return Ok(out_path);
            }
            "html" => {
                let mut html = String::from("<!doctype html><html><meta charset='utf-8'><style>body{font-family:Segoe UI,sans-serif;padding:24px}table{border-collapse:collapse;margin-bottom:24px}td,th{border:1px solid #d0d7de;padding:6px 10px;text-align:left}</style><body>");
                for s in &sheets {
                    html.push_str(&format!("<h2>{}</h2><table>", esc_html(&s.name)));
                    for (ri, r) in s.rows.iter().enumerate() {
                        html.push_str("<tr>");
                        let tag = if ri == 0 { "th" } else { "td" };
                        for c in r {
                            html.push_str(&format!("<{tag}>{}</{tag}>", esc_html(c)));
                        }
                        html.push_str("</tr>");
                    }
                    html.push_str("</table>");
                }
                html.push_str("</body></html>");
                fs::write(&out_path, html.as_bytes()).map_err(|e| e.to_string())?;
                return Ok(out_path);
            }
            "md" => {
                let mut md = String::new();
                for s in &sheets {
                    md.push_str(&format!("## {}\n\n", s.name));
                    if let Some(first) = s.rows.first() {
                        let cols = first.len().max(1);
                        md.push('|');
                        for c in first {
                            md.push_str(&format!(" {} |", c.replace('|', "\\|")));
                        }
                        md.push('\n');
                        md.push('|');
                        for _ in 0..cols {
                            md.push_str(" --- |");
                        }
                        md.push('\n');
                        for r in s.rows.iter().skip(1) {
                            md.push('|');
                            for ci in 0..cols {
                                let v = r.get(ci).map(|s| s.as_str()).unwrap_or("");
                                md.push_str(&format!(" {} |", v.replace('|', "\\|")));
                            }
                            md.push('\n');
                        }
                        md.push('\n');
                    }
                }
                fs::write(&out_path, md.as_bytes()).map_err(|e| e.to_string())?;
                return Ok(out_path);
            }
            _ => {}
        }
    }

    // 5. Documents / Text / Markdown -> TXT / MD / HTML
    if matches!(
        src_cat,
        FileCategory::Docx
            | FileCategory::Doc
            | FileCategory::Fb2
            | FileCategory::Epub
            | FileCategory::Rtf
            | FileCategory::Text
            | FileCategory::Code
            | FileCategory::Markdown
    ) && matches!(target.as_str(), "txt" | "md" | "html")
    {
        let (doc_html, plain) = match src_cat {
            FileCategory::Docx => parse_docx(input)?,
            FileCategory::Doc => parse_doc(input)?,
            FileCategory::Fb2 => parse_fb2(input)?,
            FileCategory::Epub => parse_epub(input)?,
            FileCategory::Rtf => {
                let bytes = fs::read(input).map_err(|e| e.to_string())?;
                let txt = extract_rtf_text(&bytes);
                (wrap_pre_html(&txt), txt)
            }
            FileCategory::Markdown => {
                let txt = fs::read_to_string(input).map_err(|e| e.to_string())?;
                (markdown_to_html(&txt), txt)
            }
            _ => {
                let txt = String::from_utf8_lossy(&fs::read(input).map_err(|e| e.to_string())?)
                    .into_owned();
                (wrap_pre_html(&txt), txt)
            }
        };

        let result_str = match target.as_str() {
            "txt" | "md" => plain,
            "html" => format!(
                "<!doctype html><html><meta charset='utf-8'><style>body{{font-family:'Segoe UI',sans-serif;max-width:820px;margin:40px auto;padding:0 20px;line-height:1.6;color:#1f2328}}table{{border-collapse:collapse}}td,th{{border:1px solid #d0d7de;padding:6px 10px}}pre{{background:#f6f8fa;padding:12px;border-radius:6px;overflow:auto}}</style><body>{doc_html}</body></html>"
            ),
            _ => plain,
        };
        fs::write(&out_path, result_str.as_bytes()).map_err(|e| e.to_string())?;
        return Ok(out_path);
    }

    Err(format!(
        "Конвертация из .{src_ext} в .{target} пока не поддерживается"
    ))
}

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "ico" | "gif" | "tiff" | "tif"
    )
}

fn is_media_target(ext: &str) -> bool {
    matches!(
        ext,
        "mp3" | "wav" | "flac" | "ogg" | "opus" | "aac" | "m4a" | "mp4" | "webm" | "gif" | "webp"
    )
}

fn convert_image(input: &Path, target: &str, out_path: &Path) -> Result<(), String> {
    let img = image::open(input).map_err(|e| format!("Ошибка декодирования изображения: {e}"))?;
    let fmt = match target {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::WebP,
        "bmp" => ImageFormat::Bmp,
        "ico" => ImageFormat::Ico,
        "gif" => ImageFormat::Gif,
        "tiff" | "tif" => ImageFormat::Tiff,
        _ => return Err(format!("Неизвестный формат изображения: {target}")),
    };

    if fmt == ImageFormat::Jpeg {
        let rgb = img.to_rgb8();
        rgb.save_with_format(out_path, fmt)
            .map_err(|e| format!("Ошибка сохранения JPG: {e}"))?;
    } else if fmt == ImageFormat::Ico {
        let resized = if img.width() > 256 || img.height() > 256 {
            img.resize(256, 256, image::imageops::FilterType::Lanczos3)
        } else {
            img
        };
        resized
            .save_with_format(out_path, fmt)
            .map_err(|e| format!("Ошибка сохранения ICO: {e}"))?;
    } else {
        img.save_with_format(out_path, fmt)
            .map_err(|e| format!("Ошибка сохранения изображения: {e}"))?;
    }
    Ok(())
}

fn convert_media_ffmpeg(input: &Path, target: &str, out_path: &Path) -> Result<(), String> {
    let ffmpeg = find_ffmpeg().ok_or_else(|| {
        "FFmpeg не найден (положите ffmpeg.exe рядом с unifile.exe или добавьте в PATH)"
            .to_string()
    })?;

    let mut cmd = Command::new(&ffmpeg);
    cmd.arg("-y").arg("-v").arg("error").arg("-i").arg(input);

    match target {
        "mp3" => {
            cmd.args(["-vn", "-c:a", "libmp3lame", "-q:a", "2"]);
        }
        "wav" => {
            cmd.args(["-vn", "-c:a", "pcm_s16le"]);
        }
        "flac" => {
            cmd.args(["-vn", "-c:a", "flac"]);
        }
        "ogg" => {
            cmd.args(["-vn", "-c:a", "libvorbis", "-q:a", "5"]);
        }
        "opus" => {
            cmd.args(["-vn", "-c:a", "libopus", "-b:a", "160k"]);
        }
        "aac" | "m4a" => {
            cmd.args(["-vn", "-c:a", "aac", "-b:a", "192k"]);
        }
        "mp4" => {
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "23",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-movflags",
                "+faststart",
            ]);
        }
        "webm" => {
            cmd.args(["-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-c:a", "libopus"]);
        }
        "gif" => {
            cmd.args([
                "-vf",
                "fps=15,scale=640:-1:flags=lanczos,split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse",
            ]);
        }
        "webp" => {
            cmd.args(["-vcodec", "libwebp", "-lossless", "0", "-q:v", "75", "-loop", "0", "-an"]);
        }
        _ => {}
    }

    cmd.arg(out_path);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::win_shell::CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Не удалось запустить FFmpeg: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Ошибка FFmpeg: {}", err.trim()));
    }
    Ok(())
}

fn pack_to_zip(input: &Path, out_path: &Path) -> Result<(), String> {
    let f = File::create(out_path).map_err(|e| format!("Ошибка создания ZIP: {e}"))?;
    let mut zip = zip::ZipWriter::new(f);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    if input.is_file() {
        let name = input
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        let mut src = File::open(input).map_err(|e| e.to_string())?;
        std::io::copy(&mut src, &mut zip).map_err(|e| e.to_string())?;
    } else if input.is_dir() {
        add_dir_to_zip(input, input, &mut zip, opts)?;
    }

    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn add_dir_to_zip(
    root: &Path,
    dir: &Path,
    zip: &mut zip::ZipWriter<File>,
    opts: SimpleFileOptions,
) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let p = entry.path();
        let rel = p.strip_prefix(root).unwrap_or(&p);
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if p.is_dir() {
            zip.add_directory(format!("{rel_str}/"), opts)
                .map_err(|e| e.to_string())?;
            add_dir_to_zip(root, &p, zip, opts)?;
        } else if p.is_file() {
            zip.start_file(rel_str, opts).map_err(|e| e.to_string())?;
            let mut src = File::open(&p).map_err(|e| e.to_string())?;
            std::io::copy(&mut src, zip).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn pack_to_tar_gz(input: &Path, out_path: &Path) -> Result<(), String> {
    let f = File::create(out_path).map_err(|e| format!("Ошибка создания TAR.GZ: {e}"))?;
    let enc = GzEncoder::new(f, Compression::default());
    let mut tar = TarBuilder::new(enc);
    let name = input
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("data");
    if input.is_file() {
        tar.append_path_with_name(input, name)
            .map_err(|e| e.to_string())?;
    } else if input.is_dir() {
        tar.append_dir_all(name, input)
            .map_err(|e| e.to_string())?;
    }
    let enc = tar.into_inner().map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn extract_archive(input: &Path, ext: &str, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("Ошибка создания папки: {e}"))?;
    let lower = input
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if ext == "zip" || ext == "jar" || ext == "apk" {
        let f = File::open(input).map_err(|e| e.to_string())?;
        let mut archive = ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut item = archive.by_index(i).map_err(|e| e.to_string())?;
            let Some(enclosed) = item.enclosed_name() else {
                continue;
            };
            let out = dest_dir.join(enclosed);
            if item.is_dir() {
                fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            } else {
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut outfile = File::create(&out).map_err(|e| e.to_string())?;
                std::io::copy(&mut item, &mut outfile).map_err(|e| e.to_string())?;
            }
        }
        return Ok(());
    }

    if ext == "tar" || ext == "tgz" || lower.ends_with(".tar.gz") {
        let f = File::open(input).map_err(|e| e.to_string())?;
        let reader: Box<dyn Read> = if ext == "tar" {
            Box::new(BufReader::new(f))
        } else {
            Box::new(GzDecoder::new(BufReader::new(f)))
        };
        let mut tar = TarArchive::new(reader);
        tar.unpack(dest_dir).map_err(|e| e.to_string())?;
        return Ok(());
    }

    Err("Неподдерживаемый формат архива для распаковки".to_string())
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn wrap_pre_html(s: &str) -> String {
    format!("<pre>{}</pre>", esc_html(s))
}
