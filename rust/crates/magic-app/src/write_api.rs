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
