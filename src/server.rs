use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::formats::{ext_lower, read_archive_entry};
use crate::win_shell::{find_ffmpeg, instance_lock_path};

const INDEX_HTML: &str = include_str!("../ui/index.html");
const STYLE_CSS: &str = include_str!("../ui/style.css");
const APP_JS: &str = include_str!("../ui/app.js");

pub struct LocalServer {
    pub port: u16,
    pub token: String,
}

pub fn try_forward_to_running_instance(file: Option<&Path>) -> bool {
    let lock = instance_lock_path();
    let Ok(content) = std::fs::read_to_string(&lock) else {
        return false;
    };
    let mut lines = content.lines();
    let Some(port) = lines.next().and_then(|s| s.trim().parse::<u16>().ok()) else {
        return false;
    };
    let Some(token) = lines.next().map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));

    let req_path = match file {
        Some(p) => {
            let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let abs_str = abs.to_string_lossy();
            let clean = abs_str.strip_prefix(r"\\?\").unwrap_or(&abs_str);
            format!(
                "/ipc-open?token={}&path={}",
                percent_encode(token),
                percent_encode(clean)
            )
        }
        None => format!("/ipc-show?token={}", percent_encode(token)),
    };

    let req = format!("GET {req_path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = [0u8; 64];
    match stream.read(&mut resp) {
        Ok(n) if n > 0 => String::from_utf8_lossy(&resp[..n]).contains("200 OK"),
        _ => false,
    }
}

pub fn remove_instance_lock() {
    let _ = std::fs::remove_file(instance_lock_path());
}

impl LocalServer {
    pub fn start<F>(on_ipc_open: F) -> Result<Self, String>
    where
        F: Fn(Option<PathBuf>) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("Не удалось запустить локальный сервер: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = generate_token();

        let lock = instance_lock_path();
        if let Some(parent) = lock.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&lock, format!("{port}\n{token}\n"));

        let tok_clone = token.clone();
        let cb = Arc::new(on_ipc_open);

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let tok = tok_clone.clone();
                let cb_c = cb.clone();
                std::thread::spawn(move || {
                    let _ = handle_client(stream, &tok, cb_c.as_ref());
                });
            }
        });

        Ok(Self { port, token })
    }
}

fn generate_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(123456789);
    let pid = std::process::id() as u128;
    let mixed = nanos ^ (pid.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    format!("{mixed:016x}")
}

fn handle_client<F>(
    mut stream: TcpStream,
    expected_token: &str,
    on_ipc_open: &F,
) -> std::io::Result<()>
where
    F: Fn(Option<PathBuf>),
{
    let reader_stream = stream.try_clone()?;
    let mut reader = BufReader::new(reader_stream);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let (route, query_str) = match target.split_once('?') {
        Some((r, q)) => (r, q),
        None => (target, ""),
    };
    let params = parse_query(query_str);

    match route {
        "/" => {
            if params.get("token").map(|s| s.as_str()) != Some(expected_token) {
                return send_simple(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
            }
            send_simple(&mut stream, "200 OK", "text/html; charset=utf-8", INDEX_HTML.as_bytes())
        }
        "/style.css" => send_simple(&mut stream, "200 OK", "text/css; charset=utf-8", STYLE_CSS.as_bytes()),
        "/app.js" => send_simple(
            &mut stream,
            "200 OK",
            "application/javascript; charset=utf-8",
            APP_JS.as_bytes(),
        ),
        "/ipc-open" => {
            if params.get("token").map(|s| s.as_str()) != Some(expected_token) {
                return send_simple(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
            }
            let path = params.get("path").map(PathBuf::from);
            on_ipc_open(path);
            send_simple(&mut stream, "200 OK", "text/plain", b"OK")
        }
        "/ipc-show" => {
            if params.get("token").map(|s| s.as_str()) != Some(expected_token) {
                return send_simple(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
            }
            on_ipc_open(None);
            send_simple(&mut stream, "200 OK", "text/plain", b"OK")
        }
        "/raw" => {
            if params.get("token").map(|s| s.as_str()) != Some(expected_token) {
                return send_simple(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
            }
            let Some(path_str) = params.get("path") else {
                return send_simple(&mut stream, "400 Bad Request", "text/plain", b"Missing path");
            };
            serve_file_range(
                &mut stream,
                Path::new(path_str),
                headers.get("range").map(|s| s.as_str()),
                method == "HEAD",
            )
        }
        "/transcode" => {
            if params.get("token").map(|s| s.as_str()) != Some(expected_token) {
                return send_simple(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
            }
            let Some(path_str) = params.get("path") else {
                return send_simple(&mut stream, "400 Bad Request", "text/plain", b"Missing path");
            };
            serve_ffmpeg_stream(&mut stream, Path::new(path_str))
        }
        "/zip-entry" => {
            if params.get("token").map(|s| s.as_str()) != Some(expected_token) {
                return send_simple(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
            }
            let (Some(path_str), Some(entry)) = (params.get("path"), params.get("entry")) else {
                return send_simple(&mut stream, "400 Bad Request", "text/plain", b"Missing params");
            };
            match read_archive_entry(Path::new(path_str), entry) {
                Ok(bytes) => {
                    let mime = mime_for_path(Path::new(entry));
                    send_simple(&mut stream, "200 OK", mime, &bytes)
                }
                Err(err) => send_simple(&mut stream, "404 Not Found", "text/plain; charset=utf-8", err.as_bytes()),
            }
        }
        _ => send_simple(&mut stream, "404 Not Found", "text/plain", b"Not Found"),
    }
}

fn send_simple(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn serve_file_range(
    stream: &mut TcpStream,
    path: &Path,
    range_header: Option<&str>,
    head_only: bool,
) -> std::io::Result<()> {
    let Ok(mut file) = File::open(path) else {
        return send_simple(stream, "404 Not Found", "text/plain", b"File not found");
    };
    let len = file.metadata()?.len();
    let mime = mime_for_path(path);

    let (start, end, is_partial) = if let Some(rh) = range_header {
        if let Some(spec) = rh.strip_prefix("bytes=") {
            let first = spec.split(',').next().unwrap_or("");
            if let Some((s_str, e_str)) = first.split_once('-') {
                let s = s_str.trim().parse::<u64>().unwrap_or(0);
                let e = if e_str.trim().is_empty() {
                    len.saturating_sub(1)
                } else {
                    e_str.trim().parse::<u64>().unwrap_or(len.saturating_sub(1)).min(len.saturating_sub(1))
                };
                if s <= e && s < len {
                    (s, e, true)
                } else {
                    let h = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nConnection: close\r\n\r\n");
                    return stream.write_all(h.as_bytes());
                }
            } else {
                (0, len.saturating_sub(1), false)
            }
        } else {
            (0, len.saturating_sub(1), false)
        }
    } else {
        (0, len.saturating_sub(1), false)
    };

    let chunk_len = if len == 0 { 0 } else { end - start + 1 };
    let header = if is_partial {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\nContent-Length: {chunk_len}\r\nContent-Disposition: inline\r\nConnection: close\r\n\r\n"
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\nContent-Disposition: inline\r\nConnection: close\r\n\r\n"
        )
    };

    stream.write_all(header.as_bytes())?;
    if head_only || chunk_len == 0 {
        return stream.flush();
    }

    file.seek(SeekFrom::Start(start))?;
    let mut remaining = chunk_len;
    let mut buf = [0u8; 65536];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = file.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        if stream.write_all(&buf[..n]).is_err() {
            break;
        }
        remaining -= n as u64;
    }
    let _ = stream.flush();
    Ok(())
}

fn serve_ffmpeg_stream(stream: &mut TcpStream, path: &Path) -> std::io::Result<()> {
    let Some(ffmpeg) = find_ffmpeg() else {
        return send_simple(stream, "503 Service Unavailable", "text/plain", b"FFmpeg not found");
    };

    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "24",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::win_shell::CREATE_NO_WINDOW);
    }

    let Ok(mut child) = cmd.spawn() else {
        return send_simple(stream, "500 Internal Server Error", "text/plain", b"Failed to spawn ffmpeg");
    };

    let header = "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if stream.write_all(header.as_bytes()).is_err() {
        let _ = child.kill();
        return Ok(());
    }

    if let Some(mut stdout) = child.stdout.take() {
        let mut buf = [0u8; 32768];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if stream.write_all(&buf[..n]).is_err() {
                        let _ = child.kill();
                        break;
                    }
                }
                Err(_) => {
                    let _ = child.kill();
                    break;
                }
            }
        }
    }
    let _ = child.wait();
    Ok(())
}

pub fn mime_for_path(path: &Path) -> &'static str {
    match ext_lower(path).as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "aac" | "m4a" => "audio/mp4",
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" | "md" | "log" | "csv" | "json" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(val) = u8::from_str_radix(
                std::str::from_utf8(&raw[i + 1..i + 3]).unwrap_or(""),
                16,
            ) {
                bytes.push(val);
                i += 3;
                continue;
            }
        } else if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
            continue;
        }
        bytes.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
