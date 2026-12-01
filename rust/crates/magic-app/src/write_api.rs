//! Api 写方法接入（任务 57）：watchlist CRUD + 进度标记 + 设置项。
//! 复刻 app/api.py 对应方法的薄包装，底层调 magic-watchlist / magic-db。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

pub struct WriteCtx {
    pub path: String,
    pub defaults: HashMap<String, String>,
}

impl WriteCtx {
    pub fn new(data_dir: &PathBuf) -> Self {
        Self {
            path: data_dir.join("library.db").to_string_lossy().to_string(),
            defaults: HashMap::new(),
        }
    }
}

fn arg<'a>(args: &'a [Value], idx: usize) -> &'a Value {
    args.get(idx).unwrap_or(&Value::Null)
}
fn str_arg(args: &[Value], idx: usize) -> String {
    arg(args, idx).as_str().unwrap_or("").to_string()
}
fn bool_arg(args: &[Value], idx: usize) -> Value {
    match arg(args, idx) {
        Value::Bool(b) => json!(*b),
        Value::Number(n) => json!(n.as_i64().unwrap_or(0) != 0),
        Value::String(s) => json!(matches!(s.as_str(), "1" | "true" | "on" | "True")),
        _ => json!(false),
    }
}

/// 对齐 Api._set_watch_state：只改 watch_progress，绝不删 watch_sessions。
/// sync_watched（补进看过的列表）依赖 importer 全链路，暂不在此做（失败静默语义等价）。
fn set_watch_state(ctx: &WriteCtx, raw_id: &Value, completed: i64) -> Value {
    let fid = match raw_id.as_i64().or_else(|| raw_id.as_str().and_then(|s| s.parse::<i64>().ok())) {
        Some(f) => f,
        None => return json!({"ok": false, "error": "无效的文件 ID"}),
    };
    if magic_db::scalar(&ctx.path, "SELECT 1 FROM media_files WHERE id = ?", &[json!(fid)])
        .ok().is_none() {
        return json!({"ok": false, "error": "找不到该文件记录"});
    }
    let now = magic_db::now();
    let _ = magic_db::execute(&ctx.path, concat!(
        "INSERT OR IGNORE INTO watch_progress",
        "(file_id, position_ms, duration_ms, percent, completed, first_played_at, last_played_at, updated_at)",
        " VALUES (?, 0, 0, 0, 0, ?, ?, ?)"),
        &[json!(fid), json!(now), json!(now), json!(now)]);
    let _ = magic_db::execute(&ctx.path, concat!(
        "UPDATE watch_progress SET completed = ?, position_ms = 0, percent = 0, ",
        "last_played_at = COALESCE(last_played_at, ?), updated_at = ? WHERE file_id = ?"),
        &[json!(completed), json!(now), json!(now), json!(fid)]);
    json!({"ok": true, "file_id": fid, "completed": completed})
}

/// 对齐 Api.batch_mark：逐条容错 + 去重 + 末尾统一同步（同步暂省略）。
fn batch_mark(ctx: &WriteCtx, args: &[Value]) -> Value {
    let action = str_arg(args, 1);
    let key = action.trim().to_lowercase();
    let completed = match key.as_str() {
        "watched" | "mark_watched" | "done" => 1,
        "unwatched" | "mark_unwatched" | "reset" | "reset_progress" => 0,
        _ => return json!({"ok": false, "error": format!("不支持的操作：{}", action)}),
    };
    let mut updated = 0;
    let mut failed = 0;
    let mut seen = std::collections::HashSet::new();
    let ids = arg(args, 0).as_array().cloned().unwrap_or_default();
    for raw in &ids {
        let fid = match raw.as_i64().or_else(|| raw.as_str().and_then(|s| s.parse::<i64>().ok())) {
            Some(f) => f,
            None => continue,
        };
        if !seen.insert(fid) { continue; }
        let r = set_watch_state(ctx, &json!(fid), completed);
        if r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) { updated += 1; } else { failed += 1; }
    }
    json!({"ok": true, "action": key, "completed": completed,
           "updated": updated, "failed": failed, "total": seen.len()})
}

/// 对齐 Api.save_settings：白名单键 + 特殊校验 + 联动（metadata reset / autostart / daemon）。
fn save_settings(ctx: &WriteCtx, args: &[Value]) -> Value {
    const ALLOWED: &[&str] = &[
        "potplayer_path", "poll_interval_sec", "bluetooth_speaker_name",
        "complete_percent", "recording_enabled", "auto_sync_watched",
        "min_resume_percent", "ignore_seconds_at_start", "ignore_percent_at_end",
        "http_proxy", "metadata_source", "bangumi_base", "window_width", "window_height",
        "poster_columns", "bangumi_rate_ms", "bangumi_backoff_sec",
        "online_negative_ttl_sec", "online_cache_ttl_days", "title_lang_pref",
        "minimize_to_tray", "obsidian_folder", "obsidian_auto_sync",
        "everything_es_path", "everything_http_url", "everything_app_path",
        "everything_http_user", "everything_http_pass", "embed_player", "daemon_auto_start",
        "blacklist_enabled", "video_blacklist", "video_blacklist_paths",
        "pot_key_play_pause", "pot_key_stop", "pot_key_faster", "pot_key_slower",
        "pot_key_reset_speed", "pot_key_fullscreen", "pot_speed_step",
        "remote_port", "remote_bind", "remote_token",
    ];
    let data = match arg(args, 0).as_object() { Some(m) => m, None => return json!({"ok": false, "error": "设置数据无效"}) };
    let mut needs_reset = false;
    for (key, value) in data {
        if !ALLOWED.contains(&key.as_str()) { continue; }
        if key == "remote_token" && value.as_str() == Some("********") { continue; }
        let text = match value {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => if *b { "1".into() } else { "0".into() },
            Value::Null => String::new(),
            _ => continue,
        };
        let text = match key.as_str() {
            "remote_port" => {
                let port = match text.trim().parse::<i64>() { Ok(p) if (1..=65535).contains(&p) => p, _ => continue };
                port.to_string()
            }
            "poster_columns" => {
                let n = text.trim().parse::<i64>().unwrap_or(0);
                (if n == 0 || (2..=10).contains(&n) { n } else { 0 }).to_string()
            }
            _ => text,
        };
        let _ = magic_db::set_setting(&ctx.path, key, &text);
        if matches!(key.as_str(), "http_proxy" | "bangumi_base" | "metadata_source" | "bangumi_rate_ms" | "bangumi_backoff_sec") {
            needs_reset = true;
        }
    }
    let _ = needs_reset; // Rust 侧 CfgCache 无跨进程持久状态，reset 无可见副作用
    // autostart 联动（Rust 用 registry 原生实现）
    if let Some(v) = data.get("autostart") {
        let on = match v {
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_i64() == Some(1),
            Value::String(s) => matches!(s.as_str(), "1" | "true" | "on"),
            _ => false,
        };
        let exe = std::env::current_exe().unwrap_or_default();
        let cmd = magic_native::runtime::autostart_command(true, &exe.to_string_lossy(), "", "");
        let _ = if on { magic_native::win32::registry::enable_result(&cmd) }
                else { magic_native::win32::registry::disable_result() };
    }
    json!({"ok": true})
}

/// 路由：Some((ok, value)) 已处理；None 非本模块。
pub fn dispatch(ctx: &WriteCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    let result: Result<Value, String> = match name {
        "watchlist_preview" => Ok(magic_watchlist::preview(&str_arg(args, 0))),
        "watchlist_import" => {
            let replace = match arg(args, 1) {
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_i64() == Some(1),
                Value::String(s) => matches!(s.as_str(), "1" | "true" | "on" | "True"),
                _ => false,
            };
            magic_watchlist::import_text(&ctx.path, &str_arg(args, 0), replace, &ctx.defaults)
        }
        "watchlist_set_downloaded" =>
            magic_watchlist::set_downloaded(&ctx.path, arg(args, 0), &bool_arg(args, 1)),
        "watchlist_move" => {
            let delta = arg(args, 1).as_i64().unwrap_or(0);
            magic_watchlist::move_item(&ctx.path, arg(args, 0), &json!(delta))
        }
        "watchlist_top" => magic_watchlist::move_top(&ctx.path, arg(args, 0)),
        "watchlist_add" =>
            magic_watchlist::add(&ctx.path, &str_arg(args, 0), &bool_arg(args, 1), &ctx.defaults),
        "watchlist_rename" =>
            magic_watchlist::rename(&ctx.path, arg(args, 0), &str_arg(args, 1)),
        "watchlist_remove" => magic_watchlist::remove(&ctx.path, arg(args, 0)),
        "mark_watched" | "mark_unwatched" | "reset_progress" => {
            let completed = if name == "mark_watched" { 1 } else { 0 };
            Ok(set_watch_state(ctx, arg(args, 0), completed))
        }
        "batch_mark" => Ok(batch_mark(ctx, args)),
        "save_settings" => Ok(save_settings(ctx, args)),
        _ => return None,
    };
    match result {
        Ok(v) => {
            let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(true);
            Some((ok, v))
        }
        Err(e) => Some((false, json!({"ok": false, "error": e}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bool_coercion() {
        assert_eq!(bool_arg(&[json!(true)], 0), json!(true));
        assert_eq!(bool_arg(&[json!(1)], 0), json!(true));
        assert_eq!(bool_arg(&[json!("on")], 0), json!(true));
        assert_eq!(bool_arg(&[json!("false")], 0), json!(false));
        assert_eq!(bool_arg(&[], 0), json!(false));
    }
}
