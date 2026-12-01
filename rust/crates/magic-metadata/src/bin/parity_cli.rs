//! magic-metadata parity CLI：stdin 逐行 JSON，stdout 逐行 JSON。
//! op: normalize / strip_season / season_hint / has_cjk / lookup
use magic_metadata::{entry, has_cjk, normalize, season_hint, strip_season, Index};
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
            Ok(v) => v,
            Err(_) => { let _ = writeln!(out, "{{}}"); continue; }
        };
        let op = s(&req, "op");
        let title = s(&req, "title");
        let result = match op.as_str() {
            "normalize" => json!(normalize(&title)),
            "strip_season" => json!(strip_season(&title)),
            "season_hint" => match season_hint(&title) { Some(n) => json!(n), None => Value::Null },
            "has_cjk" => json!(has_cjk(&title)),
            "lookup" => {
                let mut idx = Index::new();
                if let Some(items) = req.get("items").and_then(|v| v.as_array()) {
                    for it in items {
                        let cn = s(it, "title_cn");
                        let orig = s(it, "title_orig");
                        let aliases: Vec<String> = it.get("aliases").and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                            .unwrap_or_default();
                        let bgm = it.get("bgm_id").cloned().unwrap_or(Value::Null);
                        let season = it.get("season_no").and_then(|v| v.as_i64());
                        let source = s(it, "source");
                        let e = entry(&cn, &orig, &aliases, if bgm.is_null() { None } else { Some(bgm) }, season, &source);
                        let keys: Vec<String> = it.get("keys").and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                            .unwrap_or_default();
                        let overwrite = it.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false);
                        idx.add(&e, &keys, overwrite);
                    }
                }
                let exact_only = req.get("exact_only").and_then(|v| v.as_bool()).unwrap_or(false);
                match idx.lookup(&title, exact_only) { Some(e) => e, None => Value::Null }
            }
            other => json!({"error": format!("unknown op {other}")}),
        };
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
    }
}
