//! Api 系统/播放器方法接入（任务 57）：播放器状态、快进、内嵌播放、安全链接打开、
//! 目录打开、远程服务进程管理。对齐 app/api.py 对应方法。

use serde_json::{json, Value};
use std::path::PathBuf;

pub struct SystemCtx {
    pub resource_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl SystemCtx {
    pub fn new(resource_dir: &PathBuf, data_dir: &PathBuf) -> Self {
        Self { resource_dir: resource_dir.clone(), data_dir: data_dir.clone() }
    }
    pub fn db_path(&self) -> String {
        self.data_dir.join("library.db").to_string_lossy().to_string()
    }
}

fn arg<'a>(args: &'a [Value], i: usize) -> &'a Value {
    args.get(i).unwrap_or(&Value::Null)
}
fn s(args: &[Value], i: usize) -> String { arg(args, i).as_str().unwrap_or("").to_string() }
fn i64arg(args: &[Value], i: usize, d: i64) -> i64 {
    arg(args, i).as_i64().or_else(|| arg(args, i).as_f64().map(|v| v as i64)).unwrap_or(d)
}
fn f64arg(args: &[Value], i: usize, d: f64) -> f64 {
    arg(args, i).as_f64().or_else(|| arg(args, i).as_i64().map(|v| v as f64)).unwrap_or(d)
}

/// 路由。
pub fn dispatch(ctx: &SystemCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    let result = match name {
        "get_player_status" => Some(player_status(ctx)),
        "player_fast_forward" => Some(fast_forward(args)),
        "open_url" => Some(open_url(args)),
        "open_data_folder" => Some(open_folder(&ctx.data_dir)),
        "open_export_folder" => Some(open_folder(&ctx.data_dir.join("exports"))),
        "everything_open" => Some(open_external_file(&s(args, 0))),
        "remote_status" => Some(remote_status(ctx)),
        "start_remote" => Some(start_remote(ctx)),
        "stop_remote" => Some(stop_remote(ctx)),
        _ => None,
    };
    result.map(|v| {
        let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(true);
        (ok, v)
    })
}

/// 对齐 Api.get_player_status：read_status + 反查 file_id/title_cn。
fn player_status(ctx: &SystemCtx) -> Value {
    let mut status = magic_native::win32::potplayer_win::read_status(0);
    if status.get("available").and_then(|v| v.as_bool()).unwrap_or(false) {
        let name = status.get("media_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !name.is_empty() {
            let db = ctx.db_path();
            let row = magic_db::row(&db, concat!(
                "SELECT id, title_cn, title_guess FROM media_files ",
                "WHERE filename=? OR path=? OR title_guess=? LIMIT 1"),
                &[json!(name), json!(name), json!(name)]).ok().flatten();
            if let Some(r) = row {
                let fid = r.get("id").and_then(|v| v.as_i64());
                let title = r.get("title_cn").and_then(|v| v.as_str())
                    .or_else(|| r.get("title_guess").and_then(|v| v.as_str()))
                    .unwrap_or(name.as_str()).to_string();
                if let Some(obj) = status.as_object_mut() {
                    obj.insert("file_id".into(), fid.map(|v| json!(v)).unwrap_or(Value::Null));
                    obj.insert("title_cn".into(), json!(title));
                }
            } else if let Some(obj) = status.as_object_mut() {
                obj.insert("file_id".into(), Value::Null);
                obj.insert("title_cn".into(), json!(name));
            }
        }
    }
    status
}

/// 对齐 Api.player_fast_forward：1~3600s，绝对毫秒跳转，到片尾不假成功。
fn fast_forward(args: &[Value]) -> Value {
    let delta_s = f64arg(args, 0, 85.0);
    if !(1.0..=3600.0).contains(&delta_s) {
        return json!({"ok": false, "error": "快进秒数只能在 1~3600 之间"});
    }
    // 内嵌后 PotPlayer 是子窗口：从 embed 状态读缓存 hwnd，与 potplayer.find_window 回退一致。
    let cached = magic_native::win32::embed::status_locked()
        .get("pot_hwnd").and_then(|v| v.as_i64()).unwrap_or(0) as isize;
    let status = magic_native::win32::potplayer_win::read_status(cached);
    if !status.get("available").and_then(|v| v.as_bool()).unwrap_or(false) {
        return json!({"ok": false, "error": status.get("reason").cloned().unwrap_or_else(|| json!("PotPlayer 未运行"))});
    }
    let position = status.get("position_ms").and_then(|v| v.as_i64()).unwrap_or(0);
    let duration = status.get("duration_ms").and_then(|v| v.as_i64()).unwrap_or(0);
    let delta_ms = (delta_s * 1000.0).round() as i64;
    let mut target = position + delta_ms;
    if duration > 0 { target = target.min(duration); }
    if target <= position {
        return json!({"ok": true, "position_ms": position, "target_ms": position,
                      "delta_ms": 0, "at_end": true});
    }
    let hwnd = magic_native::win32::potplayer_win::find_window(cached);
    if hwnd == 0 || !magic_native::win32::potplayer_win::post_status(hwnd, 0x5005, target as isize) {
        return json!({"ok": false, "error": "跳转失败：找不到播放器窗口", "position_ms": position});
    }
    json!({"ok": true, "position_ms": position, "target_ms": target,
           "delta_ms": target - position, "at_end": false})
}

/// 对齐 Api.open_url：只放行 http/https，不拼 shell 命令。
fn open_url(args: &[Value]) -> Value {
    let text = s(args, 0);
    let text = text.trim();
    if text.is_empty() { return json!({"ok": false, "error": "链接为空"}); }
    let lower = text.to_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return json!({"ok": false, "error": "只支持 http / https 链接"});
    }
    let after = text.split_once("://").map(|(_, r)| r).unwrap_or("");
    if after.is_empty() || after.starts_with('/') {
        return json!({"ok": false, "error": "链接缺少域名"});
    }
    #[cfg(windows)]
    let opened = std::process::Command::new("cmd")
        .args(["/c", "start", "", text]).spawn().is_ok();
    #[cfg(not(windows))]
    let opened = false;
    if opened { json!({"ok": true, "url": text}) }
    else { json!({"ok": false, "error": "没能唤起默认浏览器"}) }
}

/// 对齐 Api.open_data_folder / open_export_folder（os.startfile）。
fn open_folder(path: &PathBuf) -> Value {
    let _ = std::fs::create_dir_all(path);
    let p = path.to_string_lossy().to_string();
    #[cfg(windows)]
    let ok = std::process::Command::new("explorer").arg(&p).spawn().is_ok();
    #[cfg(not(windows))]
    let ok = false;
    if ok { json!({"ok": true, "path": p}) }
    else { json!({"ok": false, "error": "无法打开目录"}) }
}

/// Everything 主程序打开（Python 用 os.startfile(.exe)）。
fn open_external_file(path: &str) -> Value {
    if path.is_empty() || !std::path::Path::new(path).is_file() {
        return json!({"ok": false, "error": "程序不存在"});
    }
    #[cfg(windows)]
    let ok = std::process::Command::new("cmd").args(["/c", "start", "", path]).spawn().is_ok();
    #[cfg(not(windows))]
    let ok = false;
    json!({"ok": ok})
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_secs() as i64
}

/// remote_status：心跳标记（对齐 daemon 的心跳方案）。
fn remote_status(ctx: &SystemCtx) -> Value {
    let db = ctx.db_path();
    let empty = std::collections::HashMap::new();
    let hb = magic_db::get_int(&db, "remote_heartbeat", 0, &empty).unwrap_or(0);
    let running = hb > 0 && now_secs() - hb <= 8;
    let port = magic_db::get_int(&db, "remote_port", 8766, &empty).unwrap_or(8766);
    json!({"running": running, "heartbeat": hb, "port": port,
           "listening": running, "ok": true})
}

fn start_remote(ctx: &SystemCtx) -> Value {
    let st = remote_status(ctx);
    if st.get("running").and_then(|v| v.as_bool()).unwrap_or(false) {
        return json!({"ok": true, "already": true, "pid": 0});
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return json!({"ok": false, "error": e.to_string()}),
    };
    match std::process::Command::new(exe).arg("--remote-server").spawn() {
        Ok(c) => json!({"ok": true, "pid": c.id()}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

fn stop_remote(ctx: &SystemCtx) -> Value {
    let db = ctx.db_path();
    let _ = magic_db::set_setting(&db, "remote_stop_request", "1");
    json!({"ok": true, "stopped": 1})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation() {
        assert_eq!(open_url(&[json!("file:///etc/passwd")])["ok"], false);
        assert_eq!(open_url(&[json!("javascript:alert(1)")])["ok"], false);
        assert_eq!(open_url(&[json!("https://")])["ok"], false);
        assert_eq!(open_url(&[])["ok"], false);
    }

    #[test]
    fn fast_forward_validation() {
        assert_eq!(fast_forward(&[json!(0)])["ok"], false);
        assert_eq!(fast_forward(&[json!(4000)])["ok"], false);
    }
}
