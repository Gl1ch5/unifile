use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};
use flate2::read::GzDecoder;
use pulldown_cmark::{Options, Parser, html};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
use serde::{Deserialize, Serialize};
use tar::Archive as TarArchive;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FileCategory {
    Text,
    Markdown,
    Code,
    Spreadsheet,
    Docx,
    Doc,
    Pdf,
    Epub,
    Fb2,
    Rtf,
    Image,
    Video,
    Audio,
    Archive,
    Folder,
    Binary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderEntryInfo {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub size_human: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveEntryInfo {
    pub name: String,
    pub size: u64,
    pub compressed_size: u64,
    pub is_dir: bool,
    pub previewable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilePayload {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub size_human: String,
    pub category: FileCategory,
    pub editable: bool,
    pub supported_conversions: Vec<String>,
    pub text: Option<String>,
    pub html: Option<String>,
    pub sheets: Option<Vec<SheetData>>,
    pub archive_entries: Option<Vec<ArchiveEntryInfo>>,
    pub folder_entries: Option<Vec<FolderEntryInfo>>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub needs_transcode: bool,
    pub hex_preview: Option<String>,
    pub note: Option<String>,
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    let mut size = bytes as f64;
    let mut idx = 0usize;
    while size >= 1024.0 && idx < UNITS.len() - 1 {
        size /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} Б")
    } else {
        format!("{size:.1} {}", UNITS[idx])
    }
}

pub fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn classify(ext: &str) -> FileCategory {
    match ext {
        "md" | "markdown" | "mdx" => FileCategory::Markdown,
        "txt" | "log" | "nfo" | "srt" | "vtt" | "ass" => FileCategory::Text,
        "json" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "xml" | "html" | "htm"
        | "css" | "scss" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "rs" | "py" | "c" | "cpp"
        | "cc" | "h" | "hpp" | "java" | "go" | "sql" | "sh" | "bat" | "cmd" | "ps1" | "env"
        | "gitignore" | "dockerfile" | "makefile" | "lua" | "php" | "rb" | "cs" | "kt"
        | "swift" | "r" | "tex" | "svg" => FileCategory::Code,
        "csv" | "tsv" | "xlsx" | "xlsm" | "xls" | "ods" | "xlsb" => FileCategory::Spreadsheet,
        "docx" => FileCategory::Docx,
        "doc" => FileCategory::Doc,
        "pdf" => FileCategory::Pdf,
        "epub" => FileCategory::Epub,
        "fb2" => FileCategory::Fb2,
        "rtf" => FileCategory::Rtf,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff" | "avif" => {
            FileCategory::Image
        }
        "mp4" | "webm" | "mov" | "m4v" | "mkv" | "avi" | "flv" | "wmv" | "mpg"
        | "mpeg" | "3gp" => FileCategory::Video,
        "mp3" | "wav" | "flac" | "ogg" | "opus" | "aac" | "m4a" | "wma" | "alac" | "aiff" => {
            FileCategory::Audio
        }
        "zip" | "tar" | "gz" | "tgz" | "jar" | "apk" => FileCategory::Archive,
        _ => FileCategory::Binary,
    }
}

pub fn conversions_for(cat: &FileCategory, ext: &str) -> Vec<String> {
    let mut list: Vec<&str> = match cat {
        FileCategory::Text | FileCategory::Code => vec!["txt", "md", "html", "zip"],
        FileCategory::Markdown => vec!["html", "txt", "zip"],
        FileCategory::Spreadsheet => vec!["xlsx", "csv", "tsv", "json", "html", "md", "zip"],
        FileCategory::Docx | FileCategory::Doc | FileCategory::Epub | FileCategory::Fb2 | FileCategory::Rtf => {
            vec!["txt", "md", "html", "zip"]
        }
        FileCategory::Image => vec!["png", "jpg", "webp", "bmp", "ico", "gif", "tiff", "zip"],
        FileCategory::Video => vec!["mp3", "wav", "flac", "ogg", "m4a", "mp4", "webm", "gif", "webp", "zip"],
        FileCategory::Audio => vec!["mp3", "wav", "flac", "ogg", "m4a", "aac", "zip"],
        FileCategory::Archive => vec!["extract", "zip", "tar.gz"],
        FileCategory::Folder => vec!["zip", "tar.gz"],
        FileCategory::Pdf | FileCategory::Binary => vec!["zip", "tar.gz"],
    };
    list.retain(|item| *item != ext);
    list.into_iter().map(String::from).collect()
}

pub fn inspect_file(path: &Path) -> Result<FilePayload, String> {
    if !path.exists() {
        return Err(format!("Файл не найден: {}", path.display()));
    }
    let meta = fs::metadata(path).map_err(|e| format!("Ошибка чтения файла: {e}"))?;
    let size = meta.len();
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let ext = ext_lower(path);
    let mut category = if meta.is_dir() {
        FileCategory::Folder
    } else {
        classify(&ext)
    };

    // For extensionless or unknown files, check if first bytes look like UTF-8 text
    if !meta.is_dir() && category == FileCategory::Binary && size > 0 && size <= 2 * 1024 * 1024 {
        if let Ok(sample) = read_head(path, 8192) {
            if is_likely_text(&sample) {
                category = FileCategory::Text;
            }
        }
    }

    let supported_conversions = conversions_for(&category, &ext);
    let mut payload = FilePayload {
        path: path.to_string_lossy().to_string(),
        name,
        ext: ext.clone(),
        size,
        size_human: human_size(size),
        category: category.clone(),
        editable: false,
        supported_conversions,
        text: None,
        html: None,
        sheets: None,
        archive_entries: None,
        folder_entries: None,
        image_width: None,
        image_height: None,
        needs_transcode: false,
        hex_preview: None,
        note: None,
    };

    match category {
        FileCategory::Text | FileCategory::Code | FileCategory::Markdown => {
            const MAX_TEXT: u64 = 12 * 1024 * 1024;
            let raw = if size > MAX_TEXT {
                payload.note = Some(format!(
                    "Показаны первые 12 МБ из {} (файл слишком большой для полного редактирования)",
                    payload.size_human
                ));
                read_head(path, MAX_TEXT as usize)?
            } else {
                payload.editable = true;
                fs::read(path).map_err(|e| format!("Ошибка чтения: {e}"))?
            };
            let text = decode_text_smart(&raw);
            if category == FileCategory::Markdown {
                payload.html = Some(markdown_to_html(&text));
            } else if ext == "svg" {
                payload.html = Some(text.clone());
            }
            payload.text = Some(text);
        }
        FileCategory::Spreadsheet => {
            let sheets = parse_spreadsheet(path, &ext)?;
            payload.editable = true;
            payload.sheets = Some(sheets);
        }
        FileCategory::Docx => {
            let (html, plain) = parse_docx(path)?;
            payload.html = Some(html);
            payload.text = Some(plain);
        }
        FileCategory::Doc => {
            let (html, plain) = parse_doc(path)?;
            payload.html = Some(html);
            payload.text = Some(plain);
        }
        FileCategory::Fb2 => {
            let (html, plain) = parse_fb2(path)?;
            payload.html = Some(html);
            payload.text = Some(plain);
        }
        FileCategory::Epub => {
            let (html, plain) = parse_epub(path)?;
            payload.html = Some(html);
            payload.text = Some(plain);
        }
        FileCategory::Rtf => {
            let bytes = fs::read(path).map_err(|e| format!("Ошибка чтения RTF: {e}"))?;
            let plain = extract_rtf_text(&bytes);
            payload.html = Some(plain_to_html(&plain));
            payload.text = Some(plain);
        }
        FileCategory::Image => {
            if let Ok((w, h)) = image::image_dimensions(path) {
                payload.image_width = Some(w);
                payload.image_height = Some(h);
            }
        }
        FileCategory::Video => {
            payload.needs_transcode = matches!(
                ext.as_str(),
                "mkv" | "avi" | "flv" | "wmv" | "ts" | "mpg" | "mpeg" | "3gp"
            );
        }
        FileCategory::Audio => {
            payload.needs_transcode = matches!(ext.as_str(), "wma" | "alac" | "aiff");
        }
        FileCategory::Archive => {
            payload.archive_entries = Some(list_archive(path, &ext)?);
        }
        FileCategory::Folder => {
            let mut items = Vec::new();
            let rd = fs::read_dir(path).map_err(|e| format!("Ошибка чтения папки: {e}"))?;
            for entry in rd.flatten().take(1000) {
                let ep = entry.path();
                let emeta = entry.metadata().ok();
                let is_dir = emeta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let esize = if is_dir {
                    0
                } else {
                    emeta.as_ref().map(|m| m.len()).unwrap_or(0)
                };
                items.push(FolderEntryInfo {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    path: ep.to_string_lossy().into_owned(),
                    is_dir,
                    size: esize,
                    size_human: if is_dir { "Папка".to_string() } else { human_size(esize) },
                });
            }
            items.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            payload.folder_entries = Some(items);
        }
        FileCategory::Pdf => {}
        FileCategory::Binary => {
            let sample = read_head(path, 2048)?;
            payload.hex_preview = Some(format_hex_dump(&sample));
        }
    }

    Ok(payload)
}

fn read_head(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut f = File::open(path).map_err(|e| format!("Ошибка открытия файла: {e}"))?;
    let mut buf = vec![0u8; limit];
    let n = f.read(&mut buf).map_err(|e| format!("Ошибка чтения файла: {e}"))?;
    buf.truncate(n);
    Ok(buf)
}

fn is_likely_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    if bytes.contains(&0) {
        return false;
    }
    std::str::from_utf8(bytes).is_ok()
}

pub fn decode_text_smart(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_owned();
    }
    bytes.iter().map(|&b| cp1251_to_char(b)).collect()
}

fn format_hex_dump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (row_idx, chunk) in bytes.chunks(16).enumerate() {
        let offset = row_idx * 16;
        out.push_str(&format!("{offset:08X}  "));
        for i in 0..16 {
            if i < chunk.len() {
                out.push_str(&format!("{:02X} ", chunk[i]));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &b in chunk {
            if (0x20..=0x7E).contains(&b) {
                out.push(b as char);
            } else {
                out.push('.');
            }
        }
        out.push_str("|\n");
    }
    out
}

pub fn markdown_to_html(md: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let parser = Parser::new_ext(md, opts);
    let mut html_out = String::new();
    html::push_html(&mut html_out, parser);
    html_out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn plain_to_html(s: &str) -> String {
    let mut out = String::new();
    for para in s.split('\n') {
        let trimmed = para.trim_end();
        if trimmed.is_empty() {
            out.push_str("<p>&nbsp;</p>");
        } else {
            out.push_str("<p>");
            out.push_str(&html_escape(trimmed));
            out.push_str("</p>");
        }
    }
    out
}

// ---------------- Spreadsheets ----------------

const MAX_SHEET_ROWS: usize = 5000;

pub fn parse_spreadsheet(path: &Path, ext: &str) -> Result<Vec<SheetData>, String> {
    if ext == "csv" || ext == "tsv" {
        let delim = if ext == "tsv" { '\t' } else { detect_csv_delimiter(path) };
        let bytes = read_head(path, 4 * 1024 * 1024)?;
        let raw = decode_text_smart(&bytes);
        let all_rows = parse_delimited(&raw, delim);
        let total = all_rows.len();
        let truncated = total > MAX_SHEET_ROWS;
        let rows = all_rows.into_iter().take(MAX_SHEET_ROWS).collect();
        return Ok(vec![SheetData {
            name: path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Sheet1")
                .to_string(),
            rows,
            total_rows: total,
            truncated,
        }]);
    }

    let mut workbook =
        open_workbook_auto(path).map_err(|e| format!("Ошибка открытия таблицы: {e}"))?;
    let sheet_names = workbook.sheet_names().to_vec();
    let mut sheets = Vec::new();

    for name in sheet_names {
        if let Ok(range) = workbook.worksheet_range(&name) {
            let total = range.height();
            let truncated = total > MAX_SHEET_ROWS;
            let mut rows = Vec::with_capacity(total.min(MAX_SHEET_ROWS));
            for row in range.rows().take(MAX_SHEET_ROWS) {
                let cells = row.iter().map(cell_to_string).collect();
                rows.push(cells);
            }
            sheets.push(SheetData {
                name,
                rows,
                total_rows: total,
                truncated,
            });
        }
    }

    if sheets.is_empty() {
        sheets.push(SheetData {
            name: "Sheet1".to_string(),
            rows: vec![],
            total_rows: 0,
            truncated: false,
        });
    }
    Ok(sheets)
}

fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if (f.fract()).abs() < 1e-12 && f.abs() < 1e15 {
                format!("{}", *f as i64)
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        other => other.to_string(),
    }
}

fn detect_csv_delimiter(path: &Path) -> char {
    if let Ok(bytes) = read_head(path, 4096) {
        let s = String::from_utf8_lossy(&bytes);
        let first_line = s.lines().next().unwrap_or("");
        let semi = first_line.matches(';').count();
        let comma = first_line.matches(',').count();
        let tab = first_line.matches('\t').count();
        if tab > comma && tab > semi {
            return '\t';
        }
        if semi > comma {
            return ';';
        }
    }
    ','
}

fn parse_delimited(input: &str, delim: char) -> Vec<Vec<String>> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            in_quotes = true;
        } else if c == delim {
            row.push(std::mem::take(&mut cell));
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

pub fn save_text_file(path: &Path, content: &str) -> Result<(), String> {
    fs::write(path, content.as_bytes()).map_err(|e| format!("Ошибка сохранения: {e}"))
}

pub fn save_table_file(path: &Path, sheets: &[SheetData]) -> Result<(), String> {
    let ext = ext_lower(path);
    if ext == "csv" || ext == "tsv" {
        let delim = if ext == "tsv" { '\t' } else { ',' };
        let rows = sheets.first().map(|s| s.rows.as_slice()).unwrap_or(&[]);
        let out = rows_to_delimited(rows, delim);
        return fs::write(path, out.as_bytes()).map_err(|e| format!("Ошибка сохранения: {e}"));
    }
    write_minimal_xlsx(path, sheets)
}

pub fn rows_to_delimited(rows: &[Vec<String>], delim: char) -> String {
    let mut out = String::new();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                out.push(delim);
            }
            let needs_quote =
                cell.contains(delim) || cell.contains('"') || cell.contains('\n') || cell.contains('\r');
            if needs_quote {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
        out.push('\n');
    }
    out
}

pub fn write_minimal_xlsx(path: &Path, sheets: &[SheetData]) -> Result<(), String> {
    let sheets = if sheets.is_empty() {
        vec![SheetData {
            name: "Sheet1".to_string(),
            rows: vec![],
            total_rows: 0,
            truncated: false,
        }]
    } else {
        sheets.to_vec()
    };

    let file = File::create(path).map_err(|e| format!("Ошибка создания XLSX: {e}"))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    // [Content_Types].xml
    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#,
    );
    for i in 1..=sheets.len() {
        ct.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        ));
    }
    ct.push_str("</Types>");
    zip.start_file("[Content_Types].xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(ct.as_bytes()).map_err(|e| e.to_string())?;

    // _rels/.rels
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    zip.start_file("_rels/.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(rels.as_bytes()).map_err(|e| e.to_string())?;

    // xl/workbook.xml & xl/_rels/workbook.xml.rels
    let mut wb = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#,
    );
    let mut wb_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (idx, s) in sheets.iter().enumerate() {
        let i = idx + 1;
        let safe_name = html_escape(&s.name);
        wb.push_str(&format!(r#"<sheet name="{safe_name}" sheetId="{i}" r:id="rId{i}"/>"#));
        wb_rels.push_str(&format!(
            r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#
        ));
    }
    wb.push_str("</sheets></workbook>");
    wb_rels.push_str("</Relationships>");

    zip.start_file("xl/workbook.xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(wb.as_bytes()).map_err(|e| e.to_string())?;
    zip.start_file("xl/_rels/workbook.xml.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(wb_rels.as_bytes()).map_err(|e| e.to_string())?;

    // Worksheets using inlineStr so no sharedStrings table needed
    for (idx, sheet) in sheets.iter().enumerate() {
        let i = idx + 1;
        let mut ws = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for (r_idx, row) in sheet.rows.iter().enumerate() {
            let r_num = r_idx + 1;
            ws.push_str(&format!(r#"<row r="{r_num}">"#));
            for (c_idx, val) in row.iter().enumerate() {
                if val.is_empty() {
                    continue;
                }
                let col_ref = col_index_to_letters(c_idx);
                if let Ok(num) = val.trim().parse::<f64>() {
                    if num.is_finite() && !val.trim().starts_with('0') || val.trim() == "0" {
                        ws.push_str(&format!(r#"<c r="{col_ref}{r_num}"><v>{num}</v></c>"#));
                        continue;
                    }
                }
                let escaped = html_escape(val);
                ws.push_str(&format!(
                    r#"<c r="{col_ref}{r_num}" t="inlineStr"><is><t xml:space="preserve">{escaped}</t></is></c>"#
                ));
            }
            ws.push_str("</row>");
        }
        ws.push_str("</sheetData></worksheet>");
        zip.start_file(format!("xl/worksheets/sheet{i}.xml"), opts)
            .map_err(|e| e.to_string())?;
        zip.write_all(ws.as_bytes()).map_err(|e| e.to_string())?;
    }

    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn col_index_to_letters(mut idx: usize) -> String {
    let mut s = String::new();
    loop {
        let rem = idx % 26;
        s.insert(0, (b'A' + rem as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    s
}

// ---------------- DOCX ----------------

pub fn parse_docx(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Ошибка открытия DOCX: {e}"))?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|e| format!("Некорректный архив DOCX: {e}"))?;

    // Map relationship IDs -> word/media/... paths
    let mut rels_map = std::collections::HashMap::new();
    if let Ok(mut rels_file) = archive.by_name("word/_rels/document.xml.rels") {
        let mut rels_xml = String::new();
        let _ = rels_file.read_to_string(&mut rels_xml);
        let mut xr = XmlReader::from_str(&rels_xml);
        let mut buf = Vec::new();
        while let Ok(ev) = xr.read_event_into(&mut buf) {
            match ev {
                XmlEvent::Empty(e) | XmlEvent::Start(e) if e.name().as_ref() == "Relationship" => {
                    let mut id = String::new();
                    let mut target = String::new();
                    for a in e.attributes().flatten() {
                        match a.key.as_ref() {
                            "Id" => id = a.value.as_ref().to_string(),
                            "Target" => target = a.value.as_ref().to_string(),
                            _ => {}
                        }
                    }
                    if !id.is_empty() && !target.is_empty() {
                        let norm = if target.starts_with("word/") {
                            target
                        } else {
                            format!("word/{}", target.trim_start_matches('/'))
                        };
                        rels_map.insert(id, norm);
                    }
                }
                XmlEvent::Eof => break,
                _ => {}
            }
            buf.clear();
        }
    }

    let mut doc_xml = String::new();
    {
        let mut doc_file = archive
            .by_name("word/document.xml")
            .map_err(|_| "В DOCX отсутствует word/document.xml".to_string())?;
        doc_file
            .read_to_string(&mut doc_xml)
            .map_err(|e| format!("Ошибка чтения document.xml: {e}"))?;
    }

    let mut xr = XmlReader::from_str(&doc_xml);
    let mut buf = Vec::new();
    let mut html_out = String::new();
    let mut plain_out = String::new();

    let mut in_para = false;
    let mut in_run = false;
    let mut in_text = false;
    let mut in_table = false;
    let mut in_row = false;
    let mut in_cell = false;

    let mut para_style = String::new();
    let mut para_html = String::new();
    let mut para_plain = String::new();
    let mut run_bold = false;
    let mut run_italic = false;

    while let Ok(ev) = xr.read_event_into(&mut buf) {
        match ev {
            XmlEvent::Start(e) => {
                let qn = e.name();
                let local = local_name_str(qn.as_ref());
                match local {
                    "tbl" => {
                        in_table = true;
                        html_out.push_str("<table class=\"doc-table\">");
                    }
                    "tr" if in_table => {
                        in_row = true;
                        html_out.push_str("<tr>");
                    }
                    "tc" if in_row => {
                        in_cell = true;
                        html_out.push_str("<td>");
                    }
                    "p" => {
                        in_para = true;
                        para_style.clear();
                        para_html.clear();
                        para_plain.clear();
                    }
                    "r" if in_para => {
                        in_run = true;
                        run_bold = false;
                        run_italic = false;
                    }
                    "t" if in_run => {
                        in_text = true;
                    }
                    _ => {}
                }
            }
            XmlEvent::Empty(e) => {
                let qn = e.name();
                let local = local_name_str(qn.as_ref());
                match local {
                    "pStyle" if in_para => {
                        for a in e.attributes().flatten() {
                            if local_name_str(a.key.as_ref()) == "val" {
                                para_style = a.value.as_ref().to_string();
                            }
                        }
                    }
                    "b" if in_run => run_bold = true,
                    "i" if in_run => run_italic = true,
                    "br" if in_run => {
                        para_html.push_str("<br>");
                        para_plain.push('\n');
                    }
                    "tab" if in_run => {
                        para_html.push_str("&emsp;");
                        para_plain.push('\t');
                    }
                    "blip" => {
                        for a in e.attributes().flatten() {
                            if local_name_str(a.key.as_ref()) == "embed" {
                                let rid = a.value.as_ref().to_string();
                                if let Some(entry) = rels_map.get(&rid) {
                                    para_html.push_str(&format!(
                                        "<img class=\"doc-img\" data-zip-entry=\"{}\" alt=\"image\">",
                                        html_escape(entry)
                                    ));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            XmlEvent::Text(e) if in_text => {
                let txt = e.as_ref();
                let mut esc = html_escape(txt);
                if run_bold {
                    esc = format!("<strong>{esc}</strong>");
                }
                if run_italic {
                    esc = format!("<em>{esc}</em>");
                }
                para_html.push_str(&esc);
                para_plain.push_str(txt);
            }
            XmlEvent::End(e) => {
                let qn = e.name();
                let local = local_name_str(qn.as_ref());
                match local {
                    "t" => in_text = false,
                    "r" => in_run = false,
                    "p" if in_para => {
                        in_para = false;
                        let tag = match para_style.as_str() {
                            "Heading1" | "Title" | "1" => "h1",
                            "Heading2" | "Subtitle" | "2" => "h2",
                            "Heading3" | "3" => "h3",
                            "Heading4" | "4" => "h4",
                            _ => "p",
                        };
                        if para_html.trim().is_empty() && !in_cell {
                            html_out.push_str("<p class=\"doc-spacer\"></p>");
                        } else if in_cell {
                            html_out.push_str(&format!("<div>{para_html}</div>"));
                        } else {
                            html_out.push_str(&format!("<{tag}>{para_html}</{tag}>"));
                        }
                        if !para_plain.trim().is_empty() {
                            if tag.starts_with('h') {
                                let hashes = "#".repeat(tag[1..].parse::<usize>().unwrap_or(1));
                                plain_out.push_str(&format!("{hashes} {para_plain}\n\n"));
                            } else {
                                plain_out.push_str(&para_plain);
                                plain_out.push_str(if in_cell { "\t" } else { "\n" });
                            }
                        }
                    }
                    "tc" if in_cell => {
                        in_cell = false;
                        html_out.push_str("</td>");
                    }
                    "tr" if in_row => {
                        in_row = false;
                        html_out.push_str("</tr>");
                        plain_out.push('\n');
                    }
                    "tbl" if in_table => {
                        in_table = false;
                        html_out.push_str("</table>");
                        plain_out.push('\n');
                    }
                    _ => {}
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok((html_out, plain_out))
}

fn local_name_str(full: &str) -> &str {
    match full.find(':') {
        Some(idx) => &full[idx + 1..],
        None => full,
    }
}

// ---------------- FB2 ----------------

pub fn parse_fb2(path: &Path) -> Result<(String, String), String> {
    let raw = fs::read(path).map_err(|e| format!("Ошибка чтения FB2: {e}"))?;
    let xml = String::from_utf8_lossy(&raw);
    let mut xr = XmlReader::from_str(&xml);
    let mut buf = Vec::new();
    let mut html_out = String::new();
    let mut plain_out = String::new();

    let mut in_body = false;
    let mut in_title = false;
    let mut in_p = false;
    let mut cur = String::new();

    while let Ok(ev) = xr.read_event_into(&mut buf) {
        match ev {
            XmlEvent::Start(e) => match local_name_str(e.name().as_ref()) {
                "body" => in_body = true,
                "title" if in_body => in_title = true,
                "p" | "v" | "subtitle" if in_body => {
                    in_p = true;
                    cur.clear();
                }
                _ => {}
            },
            XmlEvent::Text(e) if in_body && in_p => {
                cur.push_str(e.as_ref());
            }
            XmlEvent::End(e) => match local_name_str(e.name().as_ref()) {
                "body" => in_body = false,
                "title" => in_title = false,
                "p" | "v" | "subtitle" if in_p => {
                    in_p = false;
                    let esc = html_escape(cur.trim());
                    if !esc.is_empty() {
                        if in_title {
                            html_out.push_str(&format!("<h2>{esc}</h2>"));
                            plain_out.push_str(&format!("## {}\n\n", cur.trim()));
                        } else {
                            html_out.push_str(&format!("<p>{esc}</p>"));
                            plain_out.push_str(cur.trim());
                            plain_out.push_str("\n\n");
                        }
                    }
                }
                _ => {}
            },
            XmlEvent::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok((html_out, plain_out))
}

// ---------------- EPUB ----------------

pub fn parse_epub(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Ошибка открытия EPUB: {e}"))?;
    let mut archive =
        ZipArchive::new(BufReader::new(file)).map_err(|e| format!("Некорректный EPUB: {e}"))?;

    let mut names: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            archive
                .by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|s| s.into_owned()))
        })
        .filter(|n| {
            let low = n.to_ascii_lowercase();
            low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm")
        })
        .collect();
    names.sort();

    let mut html_out = String::new();
    let mut plain_out = String::new();

    for name in names.into_iter().take(120) {
        if let Ok(mut entry) = archive.by_name(&name) {
            let mut content = String::new();
            let _ = entry.read_to_string(&mut content);
            let stripped = strip_html_tags(&content);
            if !stripped.trim().is_empty() {
                html_out.push_str(&plain_to_html(&stripped));
                html_out.push_str("<hr>");
                plain_out.push_str(&stripped);
                plain_out.push_str("\n\n---\n\n");
            }
        }
    }

    if html_out.is_empty() {
        html_out = "<p>Не удалось извлечь текстовые главы из EPUB.</p>".to_string();
    }
    Ok((html_out, plain_out))
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut in_skip = false;
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let lbytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_tag && bytes[i] == b'<' {
            if lbytes[i..].starts_with(b"<script") || lbytes[i..].starts_with(b"<style") {
                in_skip = true;
            }
            if lbytes[i..].starts_with(b"</p")
                || lbytes[i..].starts_with(b"<br")
                || lbytes[i..].starts_with(b"</h")
                || lbytes[i..].starts_with(b"</div")
                || lbytes[i..].starts_with(b"</li")
            {
                out.push('\n');
            }
            in_tag = true;
        } else if in_tag && bytes[i] == b'>' {
            in_tag = false;
            if in_skip {
                let before = &lbytes[..=i];
                if before.ends_with(b"</script>") || before.ends_with(b"</style>") {
                    in_skip = false;
                }
            }
        } else if !in_tag && !in_skip {
            let ch = input[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        i += 1;
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
}

// ---------------- RTF ----------------

pub fn extract_rtf_text(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut skip_depth: Option<usize> = None;
    let mut depth: usize = 0;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'{' => {
                depth += 1;
                let rest = &bytes[i + 1..];
                if skip_depth.is_none()
                    && (rest.starts_with(b"\\fonttbl")
                        || rest.starts_with(b"\\colortbl")
                        || rest.starts_with(b"\\stylesheet")
                        || rest.starts_with(b"\\info")
                        || rest.starts_with(b"\\pict")
                        || rest.starts_with(b"\\*\\"))
                {
                    skip_depth = Some(depth);
                }
                i += 1;
            }
            b'}' => {
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                let next = bytes[i];
                if next == b'\'' && i + 2 < bytes.len() {
                    let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("20");
                    if let Ok(code) = u8::from_str_radix(hex, 16) {
                        if skip_depth.is_none() {
                            out.push(cp1251_to_char(code));
                        }
                    }
                    i += 3;
                } else if next == b'\\' || next == b'{' || next == b'}' {
                    if skip_depth.is_none() {
                        out.push(next as char);
                    }
                    i += 1;
                } else if next == b'~' {
                    if skip_depth.is_none() {
                        out.push(' ');
                    }
                    i += 1;
                } else {
                    let start = i;
                    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = &bytes[start..i];
                    let num_start = i;
                    if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                        i += 1;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let num_str = std::str::from_utf8(&bytes[num_start..i]).unwrap_or("");
                    if i < bytes.len() && bytes[i] == b' ' {
                        i += 1;
                    }
                    if skip_depth.is_none() {
                        match word {
                            b"par" | b"line" => out.push('\n'),
                            b"tab" => out.push('\t'),
                            b"u" => {
                                if let Ok(n) = num_str.parse::<i32>() {
                                    let code = if n < 0 { (n + 65536) as u32 } else { n as u32 };
                                    if let Some(ch) = char::from_u32(code) {
                                        out.push(ch);
                                    }
                                    // skip fallback char
                                    if i < bytes.len() && bytes[i] != b'\\' && bytes[i] != b'{' && bytes[i] != b'}' {
                                        i += 1;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                if skip_depth.is_none() {
                    out.push(b as char);
                }
                i += 1;
            }
        }
    }
    out
}

fn cp1251_to_char(b: u8) -> char {
    match b {
        0x00..=0x7F => b as char,
        0xA8 => 'Ё',
        0xB8 => 'ё',
        0xC0..=0xFF => char::from_u32(0x0410 + (b - 0xC0) as u32).unwrap_or('?'),
        0x80 => 'Ђ',
        0x85 => '…',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0xAB => '«',
        0xBB => '»',
        0xB9 => '№',
        _ => b as char,
    }
}

// ---------------- Archives ----------------

pub fn list_archive(path: &Path, ext: &str) -> Result<Vec<ArchiveEntryInfo>, String> {
    let mut entries = Vec::new();
    let lower_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if ext == "zip" || ext == "jar" || ext == "apk" {
        let f = File::open(path).map_err(|e| format!("Ошибка открытия ZIP: {e}"))?;
        let mut archive = ZipArchive::new(BufReader::new(f))
            .map_err(|e| format!("Некорректный ZIP: {e}"))?;
        for i in 0..archive.len().min(2000) {
            if let Ok(item) = archive.by_index(i) {
                let name = match item.name() {
                    Ok(s) => s.into_owned(),
                    Err(_) => continue,
                };
                let is_dir = item.is_dir();
                entries.push(ArchiveEntryInfo {
                    previewable: !is_dir && is_previewable_entry(&name) && item.size() <= 4 * 1024 * 1024,
                    name,
                    size: item.size(),
                    compressed_size: item.compressed_size(),
                    is_dir,
                });
            }
        }
    } else if ext == "tar" || ext == "tgz" || lower_name.ends_with(".tar.gz") || ext == "gz" {
        let f = File::open(path).map_err(|e| format!("Ошибка открытия архива: {e}"))?;
        if ext == "gz" && !lower_name.ends_with(".tar.gz") {
            entries.push(ArchiveEntryInfo {
                name: path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("data")
                    .to_string(),
                size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
                compressed_size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
                is_dir: false,
                previewable: false,
            });
            return Ok(entries);
        }
        let reader: Box<dyn Read> = if ext == "tar" {
            Box::new(BufReader::new(f))
        } else {
            Box::new(GzDecoder::new(BufReader::new(f)))
        };
        let mut tar = TarArchive::new(reader);
        if let Ok(items) = tar.entries() {
            for item in items.flatten().take(2000) {
                let name = item
                    .path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let size = item.size();
                let is_dir = item.header().entry_type().is_dir();
                entries.push(ArchiveEntryInfo {
                    previewable: !is_dir && is_previewable_entry(&name) && size <= 4 * 1024 * 1024,
                    name,
                    size,
                    compressed_size: size,
                    is_dir,
                });
            }
        }
    }
    Ok(entries)
}

fn is_previewable_entry(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        classify(&ext),
        FileCategory::Text | FileCategory::Code | FileCategory::Markdown | FileCategory::Image
    )
}

pub fn read_archive_entry(path: &Path, entry_name: &str) -> Result<Vec<u8>, String> {
    let ext = ext_lower(path);
    let lower_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if matches!(ext.as_str(), "zip" | "docx" | "epub" | "xlsx" | "jar" | "apk") {
        let f = File::open(path).map_err(|e| e.to_string())?;
        let mut archive = ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
        let mut entry = archive.by_name(entry_name).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        return Ok(buf);
    }

    if ext == "tar" || ext == "tgz" || lower_name.ends_with(".tar.gz") {
        let f = File::open(path).map_err(|e| e.to_string())?;
        let reader: Box<dyn Read> = if ext == "tar" {
            Box::new(BufReader::new(f))
        } else {
            Box::new(GzDecoder::new(BufReader::new(f)))
        };
        let mut tar = TarArchive::new(reader);
        for item in tar.entries().map_err(|e| e.to_string())?.flatten() {
            if item
                .path()
                .map(|p| p.to_string_lossy() == entry_name)
                .unwrap_or(false)
            {
                let mut item = item;
                let mut buf = Vec::new();
                item.read_to_end(&mut buf).map_err(|e| e.to_string())?;
                return Ok(buf);
            }
        }
    }

    Err("Не удалось прочитать элемент архива".to_string())
}

// ---------------- Legacy Word (.doc OLE2 / CFBF) ----------------

pub fn parse_doc(path: &Path) -> Result<(String, String), String> {
    let bytes = fs::read(path).map_err(|e| format!("Ошибка чтения DOC: {e}"))?;
    if bytes.starts_with(b"{\\rtf") {
        let plain = extract_rtf_text(&bytes);
        return Ok((plain_to_html(&plain), plain));
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return parse_docx(path);
    }
    let trimmed_start = bytes
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .map(|i| &bytes[i..])
        .unwrap_or(&bytes);
    if trimmed_start.starts_with(b"<") {
        let s = String::from_utf8_lossy(&bytes);
        let plain = strip_html_tags(&s);
        return Ok((plain_to_html(&plain), plain));
    }

    const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    if !bytes.starts_with(&OLE_MAGIC) || bytes.len() < 512 {
        return Err("Неизвестный формат файла .doc".to_string());
    }

    let plain = extract_word_97_2003_text(&bytes)?;
    Ok((plain_to_html(&plain), plain))
}

fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn extract_word_97_2003_text(data: &[u8]) -> Result<String, String> {
    const FREESECT: u32 = 0xFFFF_FFFF;
    const ENDOFCHAIN: u32 = 0xFFFF_FFFE;

    let sector_shift = rd_u16(data, 30) as usize;
    let sector_size = 1usize.checked_shl(sector_shift as u32).unwrap_or(512);
    if sector_size != 512 && sector_size != 4096 {
        return Err("Неподдерживаемый размер сектора OLE2".to_string());
    }
    let mini_shift = rd_u16(data, 32) as usize;
    let mini_size = 1usize.checked_shl(mini_shift as u32).unwrap_or(64);
    let dir_start = rd_u32(data, 48);
    let mini_cutoff = rd_u32(data, 56);
    let mini_fat_start = rd_u32(data, 60);
    let difat_start = rd_u32(data, 68);
    let num_difat_sectors = rd_u32(data, 72);

    let sector_slice = |sec: u32| -> Option<&[u8]> {
        let start = 512usize.checked_add((sec as usize).checked_mul(sector_size)?)?;
        let end = start.checked_add(sector_size)?;
        data.get(start..end)
    };

    // Build FAT table from 109 DIFAT entries in header + extra DIFAT chain
    let mut fat_sectors = Vec::new();
    for i in 0..109 {
        let s = rd_u32(data, 76 + i * 4);
        if s < 0xFFFF_FFFA {
            fat_sectors.push(s);
        }
    }
    let mut cur_difat = difat_start;
    for _ in 0..num_difat_sectors.min(256) {
        let Some(sec_bytes) = sector_slice(cur_difat) else { break };
        let entries = (sector_size / 4) - 1;
        for i in 0..entries {
            let s = rd_u32(sec_bytes, i * 4);
            if s < 0xFFFF_FFFA {
                fat_sectors.push(s);
            }
        }
        cur_difat = rd_u32(sec_bytes, entries * 4);
        if cur_difat >= 0xFFFF_FFFA {
            break;
        }
    }

    let mut fat = Vec::with_capacity(fat_sectors.len() * (sector_size / 4));
    for fs_idx in fat_sectors {
        if let Some(sec_bytes) = sector_slice(fs_idx) {
            for i in 0..(sector_size / 4) {
                fat.push(rd_u32(sec_bytes, i * 4));
            }
        }
    }

    let read_chain = |start_sec: u32, limit: usize| -> Vec<u8> {
        let mut out = Vec::new();
        let mut cur = start_sec;
        let mut steps = 0usize;
        while cur < 0xFFFF_FFFA && cur != ENDOFCHAIN && cur != FREESECT && steps < 200_000 {
            if let Some(sec) = sector_slice(cur) {
                out.extend_from_slice(sec);
            } else {
                break;
            }
            if out.len() >= limit {
                break;
            }
            cur = *fat.get(cur as usize).unwrap_or(&ENDOFCHAIN);
            steps += 1;
        }
        out.truncate(limit);
        out
    };

    let dir_bytes = read_chain(dir_start, 4 * 1024 * 1024);
    let mut root_start = ENDOFCHAIN;
    let mut root_size = 0usize;
    let mut word_doc_entry: Option<(u32, usize)> = None;
    let mut table1_entry: Option<(u32, usize)> = None;
    let mut table0_entry: Option<(u32, usize)> = None;

    for chunk in dir_bytes.chunks_exact(128) {
        let name_len = (rd_u16(chunk, 64) as usize).min(64);
        if name_len < 2 {
            continue;
        }
        let u16s: Vec<u16> = chunk[0..name_len - 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let name = String::from_utf16_lossy(&u16s);
        let obj_type = chunk[66];
        let start_sec = rd_u32(chunk, 116);
        let size = rd_u32(chunk, 120) as usize;

        if obj_type == 5 {
            root_start = start_sec;
            root_size = size;
        } else if obj_type == 2 {
            match name.as_str() {
                "WordDocument" => word_doc_entry = Some((start_sec, size)),
                "1Table" => table1_entry = Some((start_sec, size)),
                "0Table" => table0_entry = Some((start_sec, size)),
                _ => {}
            }
        }
    }

    let mini_stream = if root_start < 0xFFFF_FFFA && root_size > 0 {
        read_chain(root_start, root_size)
    } else {
        Vec::new()
    };
    let mini_fat_bytes = if mini_fat_start < 0xFFFF_FFFA {
        read_chain(mini_fat_start, 2 * 1024 * 1024)
    } else {
        Vec::new()
    };
    let mini_fat: Vec<u32> = mini_fat_bytes
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();

    let read_stream = |start_sec: u32, size: usize| -> Vec<u8> {
        if (size as u32) < mini_cutoff && !mini_stream.is_empty() {
            let mut out = Vec::with_capacity(size);
            let mut cur = start_sec;
            let mut steps = 0usize;
            while cur < 0xFFFF_FFFA && steps < 200_000 && out.len() < size {
                let off = (cur as usize) * mini_size;
                if let Some(sl) = mini_stream.get(off..off + mini_size) {
                    out.extend_from_slice(sl);
                } else {
                    break;
                }
                cur = *mini_fat.get(cur as usize).unwrap_or(&ENDOFCHAIN);
                steps += 1;
            }
            out.truncate(size);
            out
        } else {
            read_chain(start_sec, size)
        }
    };

    let (wd_start, wd_size) = word_doc_entry.ok_or_else(|| "Поток WordDocument не найден".to_string())?;
    let word_doc = read_stream(wd_start, wd_size);
    if word_doc.len() < 0x1AA {
        return Err("Поток WordDocument повреждён".to_string());
    }

    let flags = rd_u16(&word_doc, 0x0A);
    let use_table1 = (flags & 0x0200) != 0;
    let table_entry = if use_table1 { table1_entry } else { table0_entry }
        .or(table1_entry)
        .or(table0_entry);

    let ccp_text = rd_u32(&word_doc, 0x4C) as usize;
    let fc_clx = rd_u32(&word_doc, 0x1A2) as usize;
    let lcb_clx = rd_u32(&word_doc, 0x1A6) as usize;

    if let Some((t_start, t_size)) = table_entry {
        let table_bytes = read_stream(t_start, t_size);
        if lcb_clx > 0 && fc_clx + lcb_clx <= table_bytes.len() {
            let clx = &table_bytes[fc_clx..fc_clx + lcb_clx];
            if let Some(raw_text) = parse_word_clx(&word_doc, clx, ccp_text) {
                return Ok(clean_word_text(&raw_text));
            }
        }
    }

    // Fallback: extract readable UTF-16LE / CP1251 runs from WordDocument
    let fc_min = rd_u32(&word_doc, 0x18) as usize;
    let fc_mac = rd_u32(&word_doc, 0x1C) as usize;
    let slice = word_doc
        .get(fc_min.min(word_doc.len())..fc_mac.min(word_doc.len()))
        .unwrap_or(&word_doc);
    let text: String = slice.iter().map(|&b| cp1251_to_char(b)).collect();
    Ok(clean_word_text(&text))
}

fn parse_word_clx(word_doc: &[u8], clx: &[u8], ccp_text: usize) -> Option<String> {
    let mut pos = 0usize;
    while pos < clx.len() {
        let clxt = clx[pos];
        if clxt == 0x01 {
            if pos + 3 > clx.len() {
                return None;
            }
            let cb = rd_u16(clx, pos + 1) as usize;
            pos += 3 + cb;
        } else if clxt == 0x02 {
            if pos + 5 > clx.len() {
                return None;
            }
            let lcb = rd_u32(clx, pos + 1) as usize;
            let pcdt = clx.get(pos + 5..pos + 5 + lcb)?;
            if pcdt.len() < 4 || (pcdt.len() - 4) % 12 != 0 {
                return None;
            }
            let n = (pcdt.len() - 4) / 12;
            let mut out = String::new();
            let mut total_chars = 0usize;

            for i in 0..n {
                let cp_start = rd_u32(pcdt, i * 4) as usize;
                let cp_end = rd_u32(pcdt, (i + 1) * 4) as usize;
                if cp_end < cp_start {
                    continue;
                }
                let count = cp_end - cp_start;
                let pcd_off = (n + 1) * 4 + i * 8;
                let fc_raw = rd_u32(pcdt, pcd_off + 2);
                let is_compressed = (fc_raw & 0x4000_0000) != 0;
                let fc = (fc_raw & 0x3FFF_FFFF) as usize;

                if is_compressed {
                    let byte_off = fc / 2;
                    let end = (byte_off + count).min(word_doc.len());
                    if byte_off < end {
                        for &b in &word_doc[byte_off..end] {
                            if ccp_text > 0 && total_chars >= ccp_text {
                                break;
                            }
                            out.push(cp1251_to_char(b));
                            total_chars += 1;
                        }
                    }
                } else {
                    let byte_off = fc;
                    let end = (byte_off + count * 2).min(word_doc.len());
                    if byte_off < end {
                        let u16s: Vec<u16> = word_doc[byte_off..end]
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect();
                        for ch in std::char::decode_utf16(u16s) {
                            if ccp_text > 0 && total_chars >= ccp_text {
                                break;
                            }
                            out.push(ch.unwrap_or(' '));
                            total_chars += 1;
                        }
                    }
                }
                if ccp_text > 0 && total_chars >= ccp_text {
                    break;
                }
            }
            return Some(out);
        } else {
            return None;
        }
    }
    None
}

fn clean_word_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_field_instr = false;
    for ch in raw.chars() {
        match ch {
            '\u{0013}' => in_field_instr = true,
            '\u{0014}' => in_field_instr = false,
            '\u{0015}' => in_field_instr = false,
            _ if in_field_instr => {}
            '\r' | '\u{000B}' => out.push('\n'),
            '\u{0007}' => out.push('\t'),
            '\u{000C}' => out.push_str("\n\n"),
            '\u{0001}' | '\u{0008}' => {}
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}
