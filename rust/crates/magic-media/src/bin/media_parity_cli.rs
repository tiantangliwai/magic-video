//! magic-media parity CLI：stdin 逐行 JSON 指令，stdout 逐行 JSON 结果。
use magic_media::covers;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let req: Value = match serde_json::from_str(&line) { Ok(v) => v, Err(_) => { let _ = writeln!(out, "{{}}"); continue; } };
        let op = req.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let title = req.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let result = match op {
            "norm_key" => json!(covers::norm_key(title)),
            "cover_key" => json!(covers::cover_key(title)),
            "season_key" => json!(covers::season_key(title)),
            "cache_filename" => json!(covers::cache_filename(title)),
            "manual_filename" => json!(covers::manual_filename(title)),
            "cn_number" => json!(covers::cn_number(title)),
            other => json!({"error": format!("unknown op {other}")}),
        };
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
    }
}
