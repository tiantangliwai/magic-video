//! magic-sites parity CLI：stdin 逐行 JSON，stdout 逐行 JSON。
use magic_sites::*;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn s(req: &Value, key: &str) -> String {
    req.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v, Err(_) => { let _ = writeln!(out, "{{}}"); continue; }
        };
        let op = s(&req, "op");
        let text = s(&req, "text");
        let result = match op.as_str() {
            "search_url" => json!(search_url(&s(&req, "source"), &text)),
            "absolute_url" => json!(absolute_url(&s(&req, "source"), &text)),
            "clean_title" => json!(clean_title(&text)),
            "unescape" => json!(unescape(&text)),
            "blocks" => json!(blocks(&text)),
            "image_urls" => json!(image_urls(&text)),
            "age_candidates" => json!(age_candidates(&text)),
            "age_entries" => json!(age_entries(&text)),
            "seeduck_entries" => json!(seeduck_entries(
                &text,
                req.get("require_image").and_then(|v| v.as_bool()).unwrap_or(false),
                req.get("legacy").and_then(|v| v.as_bool()).unwrap_or(true),
            )),
            other => json!({"error": format!("unknown op {other}")}),
        };
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
    }
}
