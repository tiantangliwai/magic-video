//! magic-watchlist 对拍 CLI：stdin 每行一条 JSON，stdout 每行一条 JSON。
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};

fn arg_str_or(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn arg_val(v: &Value, key: &str) -> Value {
    v.get(key).cloned().unwrap_or(Value::Null)
}

fn defaults(v: &Value) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(Value::Object(map)) = v.get("defaults") {
        for (k, val) in map {
            out.insert(k.clone(), match val {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        }
    }
    out
}

fn bl_state(v: &Value) -> magic_blacklist::State {
    if let Some(s) = v.get("state") {
        return serde_json::from_value(s.clone()).unwrap_or_default();
    }
    magic_blacklist::build_state("", "", "0")
}

/// Python 的 None 字段（title_raw 等）在 JSON 里是 null，MediaRow 用 String 承接会反序列化失败。
/// 先把这些字符串字段的 null 归一成 ""。
fn normalize_media_value(v: &Value) -> Value {
    let mut m = match v {
        Value::Object(m) => m.clone(),
        _ => return v.clone(),
    };
    for key in ["filename", "path", "title_raw", "title_guess", "title_cn", "display_title", "title_hay", "full_hay"] {
        if m.get(key).map_or(false, |x| x.is_null()) {
            m.insert(key.to_string(), Value::String(String::new()));
        }
    }
    Value::Object(m)
}

fn media_rows(v: &Value) -> Vec<magic_watchlist::MediaRow> {
    v.get("media")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|x| serde_json::from_value(normalize_media_value(x)).unwrap_or_else(|_| magic_watchlist::MediaRow {
                    id: Value::Null, filename: String::new(), path: String::new(),
                    title_raw: String::new(), title_guess: String::new(), title_cn: String::new(),
                    season_no: Value::Null, episode_no: Value::Null, display_title: String::new(),
                    completed: Value::Null, title_hay: String::new(), full_hay: String::new(),
                    tokens: Vec::new(),
                }))
                .collect()
        })
        .unwrap_or_default()
}

fn run_op(v: &Value) -> Result<Value, String> {
    let op = arg_str_or(v, "op");
    match op.as_str() {
        "clean_line" => Ok(json!(magic_watchlist::clean_line(&arg_str_or(v, "text")))),
        "parse_sections" => Ok(json!(magic_watchlist::parse_sections(&arg_str_or(v, "text")))),
        "preview" => Ok(magic_watchlist::preview(&arg_str_or(v, "text"))),
        "match_files" => {
            let m = magic_watchlist::match_files(&arg_str_or(v, "title"), &media_rows(v));
            Ok(json!({"count": m.count, "shown": m.shown, "keyword": m.keyword}))
        }
        "import_text" => magic_watchlist::import_text(
            &arg_str_or(v, "db_path"), &arg_str_or(v, "text"),
            v.get("replace").and_then(Value::as_bool).unwrap_or(false), &defaults(v),
        ),
        "add" => magic_watchlist::add(
            &arg_str_or(v, "db_path"), &arg_str_or(v, "title"),
            &arg_val(v, "downloaded"), &defaults(v),
        ),
        "set_downloaded" => magic_watchlist::set_downloaded(
            &arg_str_or(v, "db_path"), &arg_val(v, "item_id"), &arg_val(v, "downloaded"),
        ),
        "rename" => magic_watchlist::rename(
            &arg_str_or(v, "db_path"), &arg_val(v, "item_id"), &arg_str_or(v, "title"),
        ),
        "remove" => magic_watchlist::remove(&arg_str_or(v, "db_path"), &arg_val(v, "item_id")),
        "move" => magic_watchlist::move_item(
            &arg_str_or(v, "db_path"), &arg_val(v, "item_id"), &arg_val(v, "delta"),
        ),
        "move_top" => magic_watchlist::move_top(&arg_str_or(v, "db_path"), &arg_val(v, "item_id")),
        "media_haystacks" => {
            let rows = magic_watchlist::media_haystacks(
                &arg_str_or(v, "db_path"), &bl_state(v), &defaults(v),
            )?;
            Ok(json!(rows))
        }
        "items" => magic_watchlist::items(
            &arg_str_or(v, "db_path"), &arg_str_or(v, "keyword"), &media_rows(v), &defaults(v),
        ),
        "write_count" => Ok(json!(magic_db::write_count())),
        other => Err(format!("unknown op: {}", other)),
    }
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let result = match serde_json::from_str::<Value>(&line) {
            Ok(v) => run_op(&v).unwrap_or_else(|e| json!({"error": e})),
            Err(e) => json!({"error": format!("invalid json: {}", e)}),
        };
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
        let _ = out.flush();
    }
}
