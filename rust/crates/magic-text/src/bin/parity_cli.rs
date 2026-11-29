//! 跨语言 parity 对拍 CLI。
//! 从 stdin 读 JSON：{"op": "...", "args": [...]}
//! 向 stdout 写 JSON：{"result": ...}
//! Python 侧 parity 驱动用它逐条对照 app/textmatch.py 的输出。

use magic_text::{clean_title, local_hit, loose_title_hit, looks_like_release, match_score, normalize, query_variants};
use serde_json::{json, Value};
use std::io::{self, BufRead};

fn main() {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => continue,
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                println!("{}", json!({"error": format!("bad json: {}", e)}));
                continue;
            }
        };
        let op = req["op"].as_str().unwrap_or("");
        let args = req["args"].as_array().cloned().unwrap_or_default();
        let s = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let result = match op {
            "normalize" => json!(normalize(&s(0))),
            "clean_title" => json!(clean_title(&s(0))),
            "looks_like_release" => json!(looks_like_release(&s(0))),
            "query_variants" => {
                let limit = args.get(1).and_then(|v| v.as_u64()).unwrap_or(6) as usize;
                json!(query_variants(&s(0), limit))
            }
            "loose_title_hit" => json!(loose_title_hit(&s(0), &s(1))),
            "match_score" => json!(match_score(&s(0), &s(1))),
            "local_hit" => {
                let variants: Vec<String> = args
                    .get(1)
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                json!(local_hit(&s(0), &variants))
            }
            _ => json!({"error": format!("unknown op: {}", op)}),
        };
        println!("{}", json!({"result": result}));
    }
}
