//! magic-io 对拍 CLI：stdin 每行一条 JSON，stdout 每行一条 JSON。
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn arg_str_or(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn run_op(v: &Value) -> Result<Value, String> {
    let op = arg_str_or(v, "op");
    match op.as_str() {
        "detect_format" => Ok(json!(magic_io::detect_format(
            &arg_str_or(v, "filename"), &arg_str_or(v, "text")
        ))),
        "to_int" => {
            let val = v.get("value").cloned().unwrap_or(Value::Null);
            Ok(json!(magic_io::to_int(Some(&val))))
        }
        "parse_mal_xml" => Ok(magic_io::parse_mal_xml(&arg_str_or(v, "text"))),
        "load_json_items" => Ok(magic_io::load_json_items_json(&arg_str_or(v, "text"))),
        "parse_bangumi_json" => Ok(magic_io::parse_bangumi_json(&arg_str_or(v, "text"))),
        "parse_any" => Ok(magic_io::parse_any(&arg_str_or(v, "filename"), &arg_str_or(v, "text"))),
        "normalize_rows" => {
            let columns: Vec<String> = v.get("columns")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            let (used, values) = magic_io::normalize_rows(v.get("raw"), &columns);
            Ok(json!({"used": used, "values": values}))
        }
        "safe_folder" => Ok(json!(magic_io::safe_folder(&arg_str_or(v, "title")))),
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
