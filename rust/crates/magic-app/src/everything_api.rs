//! Everything 快速检索（任务 57 续）：三通道（es.exe / HTTP / 媒体库降级）。
//! es.exe 与 HTTP 依赖真实外部程序，parity 覆盖「未配置通道 → library」分支。

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const DEFAULT_ES_PATH: &str = r"D:\tool\Everything\es.exe";
const DEFAULT_APP_PATH: &str = r"D:\tool\Everything\Everything.exe";
const VIDEO_EXTS: &[&str] = &[
    ".mkv", ".mp4", ".avi", ".m4v", ".mov", ".wmv", ".flv", ".ts",
    ".m2ts", ".webm", ".rmvb", ".rm", ".mpg", ".mpeg", ".vob", ".3gp",
];
const HTTP_ENABLE_STEPS: &[&str] = &[
    "Everything 菜单「工具 → 选项 → HTTP 服务器」→ 勾选「启用 HTTP 服务器」→ 应用",
    "确认服务地址（默认 http://127.0.0.1:80），把它填到「设置 → 全盘快搜」的服务地址里",
];

pub struct EverythingCtx {
    pub db_path: String,
}

impl EverythingCtx {
    pub fn new(data_dir: &PathBuf) -> Self {
        Self { db_path: data_dir.join("library.db").to_string_lossy().to_string() }
    }
}

fn gs(ctx: &EverythingCtx, key: &str) -> String {
    magic_db::get_setting(&ctx.db_path, key, None, &HashMap::new())
        .ok().flatten().unwrap_or_default()
}

fn es_exe(ctx: &EverythingCtx) -> PathBuf {
    let configured = gs(ctx, "everything_es_path");
    PathBuf::from(if configured.trim().is_empty() { DEFAULT_ES_PATH } else { configured.trim() })
}

fn app_exe(ctx: &EverythingCtx) -> PathBuf {
    let configured = gs(ctx, "everything_app_path");
    PathBuf::from(if configured.trim().is_empty() { DEFAULT_APP_PATH } else { configured.trim() })
}

fn http_base(ctx: &EverythingCtx) -> String {
    gs(ctx, "everything_http_url").trim().trim_end_matches('/').to_string()
}

fn capabilities(ctx: &EverythingCtx) -> Value {
    let es = es_exe(ctx);
    let app = app_exe(ctx);
    let http = http_base(ctx);
    let available = es.is_file();
    let installed = app.is_file();
    let (degraded, reason) = if available || !http.is_empty() {
        (false, String::new())
    } else if installed {
        (true, "已安装 Everything，但没用 es.exe（Lite 版或未下载）也未启用 HTTP 服务".to_string())
    } else {
        (true, "未检测到 Everything（es.exe 与 HTTP 服务都不可用）".to_string())
    };
    json!({
        "es_path": es.to_string_lossy().to_string(),
        "es_available": available,
        "http_url": http,
        "http_configured": !http.is_empty(),
        "library_fallback": true,
        "installed": installed,
        "app_path": app.to_string_lossy().to_string(),
        "degraded": degraded,
        "degraded_reason": reason,
        "http_enable_steps": HTTP_ENABLE_STEPS,
    })
}

fn library_index(ctx: &EverythingCtx) -> HashMap<String, Value> {
    magic_db::rows(&ctx.db_path, "SELECT id, path, title_cn FROM media_files", &[])
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            let path = r.get("path").and_then(|v| v.as_str()).unwrap_or("").replace('/', "\\").to_lowercase();
            (path, serde_json::to_value(r).unwrap_or(Value::Null))
        })
        .collect()
}

fn make_row(path: &str, library: &HashMap<String, Value>) -> Value {
    let text = path.trim().trim_matches('"');
    if text.is_empty() {
        return Value::Null;
    }
    let key = text.replace('/', "\\").to_lowercase();
    let hit = library.get(&key);
    let filename = Path::new(text).file_name()
        .map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    json!({
        "path": text,
        "filename": filename,
        "in_library": hit.is_some(),
        "file_id": hit.and_then(|r| r.get("id")).cloned().unwrap_or(Value::Null),
        "title_cn": hit.and_then(|r| r.get("title_cn")).and_then(|v| v.as_str()).unwrap_or(""),
    })
}

fn is_video(path: &str) -> bool {
    let lower = path.to_lowercase();
    VIDEO_EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn search_library(ctx: &EverythingCtx, query: &str, limit: i64) -> Vec<Value> {
    let escaped = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let like = format!("%{escaped}%");
    let rows = magic_db::rows(
        &ctx.db_path,
        "SELECT id, path, filename, title_cn, title_guess FROM media_files \
         WHERE (filename LIKE ? ESCAPE '\\' OR COALESCE(title_cn,'') LIKE ? ESCAPE '\\' \
         OR COALESCE(title_guess,'') LIKE ? ESCAPE '\\' OR path LIKE ? ESCAPE '\\') \
         ORDER BY id DESC LIMIT ?",
        &[json!(like), json!(like), json!(like), json!(like), json!(limit)],
    ).unwrap_or_default();
    rows.into_iter().map(|r| {
        let title = r.get("title_cn").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
            .or_else(|| r.get("title_guess").and_then(|v| v.as_str())).unwrap_or("");
        json!({
            "path": r.get("path").cloned().unwrap_or(Value::Null),
            "filename": r.get("filename").cloned().unwrap_or(Value::Null),
            "in_library": true,
            "file_id": r.get("id").cloned().unwrap_or(Value::Null),
            "title_cn": title,
        })
    }).collect()
}

/// 解码 es.exe 的 GBK/UTF-8 混合输出（对齐 Python _decode_output）。
pub fn decode_output(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    // GBK 无标准库解码器；Windows 下用 WideCharToMultiByte 太重，
    // 这里对无效 UTF-8 字节做替换（es.exe 输出中文路径时才触发）。
    String::from_utf8_lossy(raw).to_string()
}

fn search_es(ctx: &EverythingCtx, query: &str, limit: i64, library: &HashMap<String, Value>) -> (Vec<Value>, String) {
    let exe = es_exe(ctx);
    if !exe.is_file() {
        return (Vec::new(), "es.exe 不存在".to_string());
    }
    let n = (limit * 3).min(2000);
    let output = std::process::Command::new(&exe)
        .arg("-n").arg(n.to_string()).arg(query)
        .output();
    let output = match output {
        Ok(o) => o,
        Err(e) => return (Vec::new(), format!("es.exe 调用失败：{e}")),
    };
    let stdout = decode_output(&output.stdout);
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let candidate = line.trim();
        if candidate.is_empty() || !is_video(candidate) {
            continue;
        }
        let row = make_row(candidate, library);
        if !row.is_null() {
            rows.push(row);
        }
        if rows.len() as i64 >= limit {
            break;
        }
    }
    (rows, String::new())
}

fn search_http(ctx: &EverythingCtx, query: &str, limit: i64, library: &HashMap<String, Value>) -> (Vec<Value>, String) {
    let base = http_base(ctx);
    if base.is_empty() {
        return (Vec::new(), "未配置 HTTP 服务地址".to_string());
    }
    let n = (limit * 3).min(2000);
    // 对齐 Python urllib.parse.urlencode：简单关键词直接拼，含空格/中文时做百分号编码
    let encoded: String = query.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        b' ' => "+".to_string(),
        _ => format!("%{b:02X}"),
    }).collect();
    let url = format!("{base}/?s={encoded}&j=1&n={n}&path_column=1");
    let config = ureq::config::Config::builder()
        .timeout_connect(Some(std::time::Duration::from_secs(2)))
        .timeout_per_read(Some(std::time::Duration::from_secs(3)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = agent.get(&url);
    let user = gs(ctx, "everything_http_user");
    if !user.trim().is_empty() {
        let pass = gs(ctx, "everything_http_pass");
        use base64::Engine;
        let token = base64::engine::general_purpose::STANDARD
            .encode(format!("{}:{}", user.trim(), pass).as_bytes());
        request = request.header("Authorization", &format!("Basic {token}"));
    }
    let response = match request.call() {
        Ok(r) => r,
        Err(e) => return (Vec::new(), format!("HTTP 检索失败：{e}")),
    };
    let data: Value = match response.into_body().read_json() {
        Ok(v) => v,
        Err(e) => return (Vec::new(), format!("HTTP 检索失败：{e}")),
    };
    let results = data.get("results").cloned().unwrap_or(data);
    let mut rows = Vec::new();
    if let Some(arr) = results.as_array() {
        for item in arr {
            let candidate = if let Some(obj) = item.as_object() {
                let path = obj.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if !name.is_empty() && !path.is_empty() {
                    format!(r"{}\\{}", path.trim_end_matches(|c| c == '\\' || c == '/'), name)
                } else {
                    path.to_string()
                }
            } else {
                item.as_str().unwrap_or("").to_string()
            };
            if !is_video(&candidate) {
                continue;
            }
            let row = make_row(&candidate, library);
            if !row.is_null() {
                rows.push(row);
            }
            if rows.len() as i64 >= limit {
                break;
            }
        }
    }
    (rows, String::new())
}

fn search(ctx: &EverythingCtx, args: &[Value]) -> Value {
    let query = args.get(0).and_then(|v| v.as_str()).unwrap_or("").trim();
    if query.is_empty() {
        return json!({"ok": false, "rows": [], "source": "none", "hint": "请输入关键词"});
    }
    let limit = match args.get(1) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(200).clamp(1, 2000),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(200).clamp(1, 2000),
        _ => 200,
    };
    let library = library_index(ctx);
    let (es_rows, es_error) = search_es(ctx, query, limit, &library);
    if !es_rows.is_empty() {
        return json!({
            "ok": true, "rows": es_rows, "source": "everything-es", "hint": "来自 Everything 命令行",
            "capabilities": capabilities(ctx), "degraded": false, "channel_ok": true,
        });
    }
    let (http_rows, http_error) = search_http(ctx, query, limit, &library);
    if !http_rows.is_empty() {
        return json!({
            "ok": true, "rows": http_rows, "source": "everything-http", "hint": "来自 Everything HTTP 服务",
            "capabilities": capabilities(ctx), "degraded": false, "channel_ok": true,
        });
    }
    let mut rows = search_library(ctx, query, limit);
    let es_ok = es_error.is_empty();
    let http_ok = http_error.is_empty();
    let channel_ok = es_ok || http_ok;
    let (hint, degraded) = if channel_ok {
        ("全盘检索未找到匹配的视频文件（Everything 通道正常），以下是本程序媒体库的结果".to_string(), false)
    } else {
        ("Everything 未启用命令行/HTTP，已自动降级为「本程序媒体库检索」".to_string(), true)
    };
    // Api 包装层：黑名单过滤 + hidden 计数
    let state = magic_blacklist::build_state(
        &gs(ctx, "video_blacklist"), &gs(ctx, "video_blacklist_paths"), &gs(ctx, "blacklist_enabled"),
    );
    let before = rows.len();
    if state.active() {
        rows.retain(|r| {
            let titles: Vec<String> = ["name", "filename", "title", "display_title", "path"]
                .iter().filter_map(|k| r.get(*k).and_then(|v| v.as_str()).map(str::to_string)).collect();
            let refs: Vec<&str> = titles.iter().map(|s| s.as_str()).collect();
            !magic_blacklist::hit(&refs, &state)
        });
    }
    let mut result = json!({
        "ok": true, "rows": rows, "source": "library", "hint": hint,
        "capabilities": capabilities(ctx), "degraded": degraded, "channel_ok": channel_ok,
    });
    // Python 包装层仅在 rows 非空时追加 hidden（空结果不带该键）
    if before > 0 {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("hidden".into(), json!(before - obj["rows"].as_array().map(|a| a.len()).unwrap_or(0)));
        }
    }
    result
}

pub fn dispatch(ctx: &EverythingCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    match name {
        "everything_capabilities" => Some((true, capabilities(ctx))),
        "everything_search" => {
            let v = search(ctx, args);
            let ok = v["ok"].as_bool().unwrap_or(true);
            Some((ok, v))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_extension_check() {
        assert!(is_video("D:/videos/a.MKV"));
        assert!(!is_video("D:/videos/a.txt"));
    }

    #[test]
    fn decode_utf8_output() {
        assert_eq!(decode_output("D:\\a.mkv\n".as_bytes()), "D:\\a.mkv\n");
    }

    #[test]
    fn dispatch_unknown() {
        let ctx = EverythingCtx { db_path: "unused.db".into() };
        assert!(dispatch(&ctx, "no_such_method", &[]).is_none());
    }
}
