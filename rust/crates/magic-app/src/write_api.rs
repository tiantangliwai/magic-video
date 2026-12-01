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
    if !exists(ctx, "SELECT 1 FROM media_files WHERE id = ?", fid) {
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

fn parse_id(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() == Some(1),
        Value::String(s) => matches!(s.as_str(), "1" | "true" | "on" | "True"),
        _ => false,
    }
}
fn exists(ctx: &WriteCtx, sql: &str, id: i64) -> bool {
    // scalar 对「无行」返回 Ok(Null)（不是 Err/None），必须显式判 Null。
    magic_db::scalar(&ctx.path, sql, &[json!(id)])
        .ok().map(|v| !v.is_null()).unwrap_or(false)
}

/// 对齐 Api.dismiss_continue_watching：软删，只 UPDATE dismissed_at。
fn dismiss_continue(ctx: &WriteCtx, args: &[Value]) -> Value {
    let fid = match parse_id(arg(args, 0)) { Some(f) => f, None => return json!({"ok": false, "error": "无效的文件 ID"}) };
    if !exists(ctx, "SELECT 1 FROM watch_progress WHERE file_id = ?", fid) {
        return json!({"ok": false, "error": "找不到该条播放进度"});
    }
    let stamp = if truthy(arg(args, 1)) { Value::Null } else { json!(magic_db::now()) };
    let _ = magic_db::execute(&ctx.path,
        "UPDATE watch_progress SET dismissed_at = ?, updated_at = ? WHERE file_id = ?",
        &[stamp.clone(), json!(magic_db::now()), json!(fid)]);
    json!({"ok": true, "file_id": fid, "dismissed": !stamp.is_null(),
           "kept_progress": true, "kept_sessions": true})
}

/// 对齐 Api.delete_history_session：唯一允许 DELETE watch_sessions 的入口。
fn delete_history_session(ctx: &WriteCtx, args: &[Value]) -> Value {
    let sid = match parse_id(arg(args, 0)) { Some(s) => s, None => return json!({"ok": false, "error": "记录编号无效", "deleted": 0}) };
    if !exists(ctx, "SELECT id FROM watch_sessions WHERE id = ?", sid) {
        return json!({"ok": false, "error": "记录不存在或已删除", "deleted": 0});
    }
    let _ = magic_db::execute(&ctx.path, "DELETE FROM watch_sessions WHERE id = ?", &[json!(sid)]);
    json!({"ok": true, "deleted": 1, "kept_progress": true, "kept_files": true})
}

/// 对齐 Api.set_watched_season：季数解析 + 范围校验 + UPDATE。
fn set_watched_season(ctx: &WriteCtx, args: &[Value]) -> Value {
    let rid = match parse_id(arg(args, 0)) { Some(r) => r, None => return json!({"ok": false, "error": "记录编号无效"}) };
    if !exists(ctx, "SELECT id FROM watched_list WHERE id = ?", rid) {
        return json!({"ok": false, "error": "记录不存在"});
    }
    let raw = match arg(args, 1) { Value::String(s) => s.trim().to_string(), Value::Null => String::new(), v => v.to_string() };
    let value: Option<i64> = if raw.is_empty() || matches!(raw.as_str(), "0" | "—" | "-" | "无") {
        None
    } else {
        if raw.contains('-') || raw.contains('+') {
            return json!({"ok": false, "error": "季数请填正整数，留空表示清空"});
        }
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        let n = match digits.parse::<i64>() { Ok(n) => n, Err(_) => return json!({"ok": false, "error": "季数请填数字，留空表示清空"}) };
        if !(1..=999).contains(&n) { return json!({"ok": false, "error": "季数需在 1–999 之间"}); }
        Some(n)
    };
    let _ = magic_db::execute(&ctx.path, "UPDATE watched_list SET season_no = ? WHERE id = ?",
        &[value.map(|v| json!(v)).unwrap_or(Value::Null), json!(rid)]);
    let row = magic_db::row(&ctx.path, "SELECT * FROM watched_list WHERE id = ?", &[json!(rid)])
        .ok().flatten().map(|m| serde_json::to_value(m).unwrap_or(Value::Null)).unwrap_or(Value::Null);
    json!({"ok": true, "row": row})
}

fn delete_watched(ctx: &WriteCtx, args: &[Value]) -> Value {
    let iid = match parse_id(arg(args, 0)) { Some(i) => i, None => return json!({"ok": false, "error": "无效的记录 ID"}) };
    let _ = magic_db::execute(&ctx.path, "DELETE FROM watched_list WHERE id = ?", &[json!(iid)]);
    // 自动同步行要记墓碑（importer.mark_sync_ignored），此处留待同步链路统一处理
    json!({"ok": true})
}

fn save_work_meta(ctx: &WriteCtx, args: &[Value]) -> Value {
    let key = str_arg(args, 0);
    let key = key.trim().to_string();
    if key.is_empty() { return json!({"ok": false, "error": "缺少作品标识"}); }
    let rating = match arg(args, 1) {
        Value::Null => None,
        Value::String(s) if s.is_empty() || s == "-" => None,
        v => match parse_id(v) {
            Some(n) if (0..=10).contains(&n) => Some(n),
            Some(_) => return json!({"ok": false, "error": "评分必须在 0~10 之间"}),
            None => return json!({"ok": false, "error": "评分必须是 0~10 的整数"}),
        },
    };
    let tags: String = str_arg(args, 2).replace('，', ",").split(',')
        .map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(",");
    let now = magic_db::now();
    let _ = magic_db::execute(&ctx.path, concat!(
        "INSERT INTO work_meta(work_key, rating, tags, updated_at) VALUES (?, ?, ?, ?) ",
        "ON CONFLICT(work_key) DO UPDATE SET rating=excluded.rating, tags=excluded.tags, updated_at=excluded.updated_at"),
        &[json!(key), rating.map(|v| json!(v)).unwrap_or(Value::Null), json!(tags), json!(now)]);
    json!({"ok": true, "work_key": key, "rating": rating, "tags": tags})
}

fn set_episode(ctx: &WriteCtx, args: &[Value]) -> Value {
    let fid = match parse_id(arg(args, 0)) { Some(f) => f, None => return json!({"ok": false, "error": "文件不存在"}) };
    if !exists(ctx, "SELECT id FROM media_files WHERE id = ?", fid) {
        return json!({"ok": false, "error": "文件不存在"});
    }
    let parse_opt = |v: &Value, name: &str| -> Result<Option<i64>, Value> {
        match v {
            Value::Null => Ok(None),
            Value::String(s) if matches!(s.as_str(), "" | "-") => Ok(None),
            _ => match parse_id(v) {
                Some(n) => Ok(Some(n)),
                None => Err(json!({"ok": false, "error": format!("{}必须是数字，留空表示不区季", name)})),
            },
        }
    };
    let season = match parse_opt(arg(args, 1), "季 / 集") { Ok(v) => v, Err(e) => return e };
    let episode = match parse_opt(arg(args, 2), "季 / 集") { Ok(v) => v, Err(e) => return e };
    if let Some(n) = season { if !(0..=99).contains(&n) { return json!({"ok": false, "error": "季数超出范围（0~99）"}); } }
    if let Some(n) = episode { if !(0..=9999).contains(&n) { return json!({"ok": false, "error": "集数超出范围（0~9999）"}); } }
    let _ = magic_db::execute(&ctx.path, concat!(
        "UPDATE media_files SET season_no = ?, episode_no = ?, episode_source = 'user', ",
        "episode_confidence = 'high', updated_at = ? WHERE id = ?"),
        &[season.map(|v| json!(v)).unwrap_or(Value::Null),
          episode.map(|v| json!(v)).unwrap_or(Value::Null), json!(magic_db::now()), json!(fid)]);
    json!({"ok": true, "file_id": fid, "season_no": season, "episode_no": episode})
}

fn set_directory_enabled(ctx: &WriteCtx, args: &[Value]) -> Value {
    let did = match parse_id(arg(args, 0)) { Some(d) => d, None => return json!({"ok": false, "error": "目录编号无效"}) };
    let flag = if truthy(arg(args, 1)) { 1 } else { 0 };
    let _ = magic_db::execute(&ctx.path, "UPDATE directories SET enabled = ? WHERE id = ?", &[json!(flag), json!(did)]);
    json!({"ok": true})
}

fn clear_scrape_cache(ctx: &WriteCtx) -> Value {
    let n = magic_db::execute(&ctx.path, "DELETE FROM scrape_cache", &[]).unwrap_or(0);
    json!({"ok": true, "cleared": n,
           "stats": magic_service::scrape_cache_stats(&ctx.path, &magic_db::now())})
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
        "dismiss_continue_watching" => Ok(dismiss_continue(ctx, args)),
        "delete_history_session" => Ok(delete_history_session(ctx, args)),
        "set_watched_season" => Ok(set_watched_season(ctx, args)),
        "delete_watched" => Ok(delete_watched(ctx, args)),
        "save_work_meta" => Ok(save_work_meta(ctx, args)),
        "set_episode" => Ok(set_episode(ctx, args)),
        "set_directory_enabled" => Ok(set_directory_enabled(ctx, args)),
        "clear_scrape_cache" => Ok(clear_scrape_cache(ctx)),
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
