//! magic-blacklist 对拍 CLI：stdin 每行一条 JSON，stdout 每行一条 JSON 结果。
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn arg_str(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .ok_or_else(|| format!("missing str arg: {}", key))
}

fn arg_str_or(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn state_from(v: &Value) -> Result<magic_blacklist::State, String> {
    if let Some(s) = v.get("state") {
        return serde_json::from_value(s.clone()).map_err(|e| e.to_string());
    }
    Ok(magic_blacklist::build_state(
        &arg_str_or(v, "raw_words"),
        &arg_str_or(v, "raw_paths"),
        &arg_str_or(v, "enabled_flag"),
    ))
}

fn run_op(v: &Value) -> Result<Value, String> {
    let op = arg_str(v, "op")?;
    match op.as_str() {
        "normalize_name" => Ok(json!(magic_blacklist::normalize_name(&arg_str(v, "text")?))),
        "normalize_path" => Ok(json!(magic_blacklist::normalize_path(&arg_str(v, "text")?))),
        "build_state" => Ok(serde_json::to_value(state_from(v)?).unwrap()),
        "active" => Ok(json!(state_from(v)?.active())),
        "match_text" => Ok(json!(magic_blacklist::match_text(&arg_str(v, "text")?, &state_from(v)?))),
        "hit" => {
            let names: Vec<String> = v
                .get("names")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            Ok(json!(magic_blacklist::hit(&refs, &state_from(v)?)))
        }
        "path_hit" => Ok(json!(magic_blacklist::path_hit(&arg_str(v, "path")?, &state_from(v)?))),
        "filter_rows" => {
            let rows: Vec<Value> = v
                .get("rows")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let keys: Vec<String> = v
                .get("keys")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_else(|| magic_blacklist::filter_default_keys());
            Ok(json!(magic_blacklist::filter_rows(&rows, &keys, &state_from(v)?)))
        }
        "sql_clause" => {
            let alias = arg_str_or(v, "alias");
            let alias = if alias.is_empty() { "f" } else { &alias };
            let (sql, params) = magic_blacklist::sql_clause(alias, &state_from(v)?);
            Ok(json!({"sql": sql, "params": params}))
        }
        "status" => Ok(magic_blacklist::status(&state_from(v)?)),
        other => Err(format!("unknown op: {}", other)),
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
            Ok(v) => run_op(&v).unwrap_or_else(|e| json!({"error": e})),
            Err(e) => json!({"error": format!("invalid json: {}", e)}),
        };
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
        let _ = out.flush();
    }
}
