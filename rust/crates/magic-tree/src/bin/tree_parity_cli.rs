//! magic-tree parity CLI：stdin 读 {"op":..., "rows":[...], "directories":[...], "labels":{...}}，
//! 输出 {"result": <完整树 JSON>}。供 run_tree_parity.py 对拍。
use magic_tree::{build_tree, Directory, Row};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};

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
        let rows: Vec<Row> = v.get("rows").and_then(|x| x.as_array())
            .map(|a| a.iter().map(Row::from_json).collect()).unwrap_or_default();
        let dirs: Vec<Directory> = v.get("directories").and_then(|x| x.as_array())
            .map(|a| a.iter().map(Directory::from_json).collect()).unwrap_or_default();
        let labels: HashMap<String, String> = v.get("labels").and_then(|x| x.as_object())
            .map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
            .unwrap_or_default();
        let mode = v.get("mode").and_then(|x| x.as_str()).unwrap_or("series");
        let op = v.get("op").and_then(|x| x.as_str()).unwrap_or("build_tree");
        let result = match op {
            "build_tree" => build_tree(&rows, mode, &dirs, &labels),
            "series_tree" => magic_tree::series_tree(&rows, &dirs, &labels),
            "directory_tree" => magic_tree::directory_tree(&rows, &dirs),
            _ => json!({"error": format!("unknown op: {}", op)}),
        };
        writeln!(out, "{}", json!({"result": result})).ok();
    }
}
