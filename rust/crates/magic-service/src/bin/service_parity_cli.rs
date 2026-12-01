//! magic-service 对拍 CLI：stdin 每行一条 JSON，stdout 每行一条 JSON。
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

use magic_blacklist::State as BlacklistState;

fn arg_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn arg_i64(v: &Value, key: &str, default: i64) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn state_from(v: &Value) -> BlacklistState {
    match v.get("state") {
        Some(s) => serde_json::from_value(s.clone()).unwrap_or_default(),
        None => BlacklistState::default(),
    }
}

fn run_op(v: &Value) -> Value {
    let op = arg_str(v, "op");
    let db = arg_str(v, "db_path");
    let pref = arg_str(v, "pref");
    let now = arg_str(v, "now");
    let state = state_from(v);
    match op.as_str() {
        "get_versions" => magic_service::get_versions(&db, arg_i64(v, "file_id", 0)),
        "get_stats" => magic_service::get_stats(&db, &state),
        "get_history" => magic_service::get_history(&db, arg_i64(v, "limit", 100), &pref, &state),
        "get_watch_stats" => {
            magic_service::get_watch_stats(&db, arg_i64(v, "days", 30), &pref, &state, &now)
        }
        "get_watch_calendar" => {
            magic_service::get_watch_calendar(&db, &arg_str(v, "month"), &pref, &state, &now)
        }
        "get_work_meta" => {
            let keys = v.get("work_keys").and_then(Value::as_array).cloned().unwrap_or_default();
            magic_service::get_work_meta(&db, &keys)
        }
        "get_episode_review" => {
            magic_service::get_episode_review(&db, arg_i64(v, "limit", 200), &pref, &state)
        }
        "get_watched_list" => {
            magic_service::get_watched_list(&db, arg_i64(v, "limit", 500), &arg_str(v, "keyword"), &state)
        }
        "get_directories" => magic_service::get_directories(&db),
        "scrape_cache_stats" => magic_service::scrape_cache_stats(&db, &now),
        "get_media_files" => magic_service::get_media_files(
            &db, &arg_str(v, "keyword"), arg_i64(v, "limit", 300), &pref, &state,
        ),
        "get_completed" => magic_service::get_completed(
            &db, arg_i64(v, "limit", 50), &pref, &state,
        ),
        "get_continue_watching_rows" => magic_service::get_continue_watching_rows(
            &db, arg_i64(v, "size", 50), &pref, &state,
        ),
        "media_files_page_rows" => {
            let options = v.get("options").cloned().unwrap_or_else(|| json!({}));
            let covered = v.get("covered_ids").and_then(Value::as_array).map(|a| {
                a.iter().filter_map(Value::as_i64).collect::<Vec<_>>()
            });
            magic_service::media_files_page_rows(
                &db, &options, &pref, &state,
                arg_i64(v, "page", 1), arg_i64(v, "size", 200), covered.as_deref(),
            )
        }
        "media_tree_rows" => {
            let options = v.get("options").cloned().unwrap_or_else(|| json!({}));
            let covered = v.get("covered_ids").and_then(Value::as_array).map(|a| {
                a.iter().filter_map(Value::as_i64).collect::<Vec<_>>()
            });
            magic_service::media_tree_rows(&db, &options, &pref, &state, covered.as_deref())
        }
        "media_wall_rows" => {
            let options = v.get("options").cloned().unwrap_or_else(|| json!({}));
            let covered = v.get("covered_ids").and_then(Value::as_array).map(|a| {
                a.iter().filter_map(Value::as_i64).collect::<Vec<_>>()
            });
            magic_service::media_wall_rows(&db, &options, &pref, &state, covered.as_deref())
        }
        other => json!({"error": format!("unknown op: {}", other)}),
    }
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let result = match serde_json::from_str::<Value>(&line) {
            Ok(v) => run_op(&v),
            Err(e) => json!({"error": format!("invalid json: {}", e)}),
        };
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
        let _ = out.flush();
    }
}
