//! 进程内本地 HTTP 回环服务。
//!
//! wry/WebView2 在本机不会为 `mv://localhost/__thumb/...` 发起子资源请求；
//! 把 data URI 塞进 IPC 又会在冷启动占住 UI 线程。这里用一个仅绑定 127.0.0.1
//! 的临时端口同时服务 web/ 与 data/thumbs/，WebView 按同源 HTTP 子资源加载，
//! 后端只返回短 URL。服务随主进程退出，不额外落盘、不开公网监听。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::thread;

pub struct LocalServer {
    pub base_url: String,
    #[allow(dead_code)]
    pub port: u16,
}

impl LocalServer {
    pub fn start(web_dir: PathBuf, data_dir: PathBuf) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let web = web_dir.clone();
                let data = data_dir.clone();
                thread::spawn(move || handle(stream, &web, &data));
            }
        });
        Ok(Self {
            base_url: format!("http://127.0.0.1:{port}"),
            port,
        })
    }
}

fn handle(mut stream: TcpStream, web_dir: &Path, data_dir: &Path) {
    let mut buf = [0u8; 8192];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let request = String::from_utf8_lossy(&buf[..n]);
    let target = request
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string();
    let path = target.split('?').next().unwrap_or("/");
    let decoded = url_unescape(path.trim_start_matches('/')).unwrap_or_default();
    let (file, cache) = if let Some(name) = decoded.strip_prefix("__thumb/") {
        (
            safe_join(&data_dir.join("thumbs"), name),
            "public, max-age=31536000, immutable",
        )
    } else if let Some(name) = decoded.strip_prefix("__cover/") {
        (
            safe_join(&data_dir.join("covers"), name),
            "public, max-age=31536000, immutable",
        )
    } else {
        let rel = if decoded.is_empty() { "index.html" } else { &decoded };
        (safe_join(web_dir, rel), "no-store")
    };
    let (status, content_type, body) = match file
        .filter(|p| p.is_file())
        .and_then(|p| std::fs::read(&p).ok())
    {
        Some(bytes) => ("200 OK", mime_for(&decoded), bytes),
        None => (
            "404 Not Found",
            "text/plain; charset=utf-8".to_string(),
            format!("404 Not Found: {decoded}").into_bytes(),
        ),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn url_unescape(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for part in Path::new(rel).components() {
        match part {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

fn mime_for(path: &str) -> String {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_on_loopback_and_serves_web() {
        let root = std::env::temp_dir().join(format!(
            "magic-local-http-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let web = root.join("web");
        let data = root.join("data");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(web.join("index.html"), b"hello").unwrap();
        let server = LocalServer::start(web.clone(), data).unwrap();
        assert!(server.base_url.starts_with("http://127.0.0.1:"));
        let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        stream
            .write_all(b"GET /index.html HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let response = String::from_utf8_lossy(&response);
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.ends_with("hello"));
    }

    #[test]
    fn rejects_traversal() {
        assert!(safe_join(Path::new("/tmp/base"), "../secret").is_none());
        assert_eq!(
            url_unescape("%2E%2E%2Fsecret.jpg").as_deref(),
            Some("../secret.jpg")
        );
    }
}
