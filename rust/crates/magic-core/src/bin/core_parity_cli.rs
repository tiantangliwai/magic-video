//! magic-core parity CLI：从 stdin 读 JSON 行 {"op":..., "args":[...]}，输出 {"result":...}。
//! 供 rust/parity/run_core_parity.py 对拍 Python 实现。
use magic_core::{
    clean_line, clean_watched_title, episode_from_filename, make_record, normalize_title,
    parse_filename, parse_line, parse_text, season_key, season_tokens, should_ignore, sync_key,
    under_prefix, work_title_from_filename,
};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn arg_str(args: &[Value], i: usize) -> Option<&str> {
    args.get(i).and_then(|v| v.as_str())
}
fn arg_i64(args: &[Value], i: usize) -> Option<i64> {
    args.get(i).and_then(|v| v.as_i64())
}

fn dispatch(op: &str, args: &[Value]) -> Value {
    match op {
        "parse_filename" => {
            let r = parse_filename(arg_str(args, 0).unwrap_or(""));
            json!({
                "title_guess": r.title_guess, "season_no": r.season_no,
                "episode_no": r.episode_no, "year": r.year,
                "tmdb_id": r.tmdb_id, "tvdb_id": r.tvdb_id,
                "episode_source": r.episode_source, "episode_confidence": r.episode_confidence,
            })
        }
        "normalize_title" => json!(normalize_title(arg_str(args, 0))),
        "clean_line" => json!(clean_line(arg_str(args, 0))),
        "clean_watched_title" => json!(clean_watched_title(arg_str(args, 0))),
        "season_tokens" => {
            let (seasons, rest) = season_tokens(arg_str(args, 0).unwrap_or(""));
            json!({"seasons": seasons, "rest": rest})
        }
        "season_key" => json!(season_key(arg_str(args, 0))),
        "sync_key" => json!(sync_key(arg_str(args, 0), arg_str(args, 1))),
        "work_title_from_filename" => json!(work_title_from_filename(arg_str(args, 0), arg_i64(args, 1))),
        "episode_from_filename" => json!(episode_from_filename(arg_str(args, 0), arg_i64(args, 1))),
        "parse_line" => match parse_line(arg_str(args, 0)) {
            Some(r) => json!(r),
            None => Value::Null,
        },
        "parse_text" => {
            let rows = parse_text(arg_str(args, 0));
            json!(rows)
        }
        "under_prefix" => json!(under_prefix(arg_str(args, 0).unwrap_or(""), arg_str(args, 1).unwrap_or(""))),
        "should_ignore" => {
            // args: [path, ignore_dirs[], video_exts[], ignore_patterns[]]
            let strs = |i: usize| -> Vec<String> {
                args.get(i).and_then(|v| v.as_array()).map(|a| {
                    a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()
                }).unwrap_or_default()
            };
            json!(should_ignore(arg_str(args, 0).unwrap_or(""), &strs(1), &strs(2), &strs(3)))
        }
        "make_record" => {
            json!(make_record(
                arg_str(args, 0).unwrap_or(""), arg_str(args, 1).unwrap_or(""),
                arg_i64(args, 2), arg_i64(args, 3), arg_i64(args, 4),
            ))
        }
        _ => json!({"error": format!("unknown op: {}", op)}),
    }
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let v: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => { writeln!(out, "{{\"error\":{:?}}}", e.to_string()).ok(); continue; }
        };
        let op = v.get("op").and_then(|x| x.as_str()).unwrap_or("");
        let args = v.get("args").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let result = dispatch(op, &args);
        writeln!(out, "{}", json!({"result": result})).ok();
    }
}
