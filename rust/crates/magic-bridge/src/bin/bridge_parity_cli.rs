//! magic-bridge 对拍 CLI：每行一条 JSON 操作，输出 {"result":...} 或 {"error":...}。
//! 纯契约逻辑，不碰真实库 / sidecar / 网络。
use magic_bridge::{allowlist, contract, sanitize};
use serde_json::{json, Value};
use std::io::{self, BufRead};

fn arg_str(v: &Value, key: &str) -> Result<String, String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
        .ok_or_else(|| format!("missing string arg: {}", key))
}

fn arg_bool(v: &Value, key: &str) -> Result<bool, String> {
    v.get(key).and_then(Value::as_bool).ok_or_else(|| format!("missing bool arg: {}", key))
}

fn run_op(v: &Value) -> Result<Value, String> {
    let op = arg_str(v, "op")?;
    match op.as_str() {
        "is_allowed" => Ok(json!(allowlist::is_allowed(&arg_str(v, "name")?))),
        "is_read" => Ok(json!(allowlist::is_read(&arg_str(v, "name")?))),
        "is_write" => Ok(json!(allowlist::is_write(&arg_str(v, "name")?))),
        "all_sorted" => Ok(json!(allowlist::all_sorted())),
        "read_sorted" => {
            let mut x: Vec<&str> = allowlist::READ_METHODS.to_vec();
            x.sort();
            Ok(json!(x))
        }
        "write_sorted" => {
            let mut x: Vec<&str> = allowlist::WRITE_METHODS.to_vec();
            x.sort();
            Ok(json!(x))
        }
        "sanitize_app_info" => Ok(sanitize::sanitize_app_info(
            v.get("info").unwrap_or(&Value::Null)
        )),
        "sanitize_settings" => Ok(sanitize::sanitize_settings(
            v.get("settings").unwrap_or(&Value::Null)
        )),
        "authorize" => {
            let name = arg_str(v, "name")?;
            let implemented = arg_bool(v, "implemented")?;
            match contract::authorize(&name, implemented) {
                Ok(()) => Ok(json!({"ok": true})),
                Err(msg) => Ok(json!({"ok": false, "error": msg})),
            }
        }
        "wrap_result" => {
            let name = arg_str(v, "name")?;
            let result = v.get("result").cloned().unwrap_or(Value::Null);
            Ok(contract::wrap_result(&name, result))
        }
        "wrap_type_error" => Ok(contract::wrap_type_error(&arg_str(v, "detail")?)),
        "wrap_exception" => Ok(contract::wrap_exception(&arg_str(v, "detail")?)),
        "bridge_call" => {
            let name = arg_str(v, "name")?;
            let implemented = arg_bool(v, "implemented")?;
            let exec = match v.get("exec").and_then(Value::as_str).unwrap_or("ok") {
                "ok" => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                "type" => Err(("type".to_string(), arg_str(v, "detail").unwrap_or_default())),
                "exception" => Err(("exception".to_string(), arg_str(v, "detail").unwrap_or_default())),
                other => return Err(format!("unknown exec kind: {}", other)),
            };
            Ok(contract::bridge_call(&name, implemented, exec))
        }
        _ => Err(format!("unknown op: {}", op)),
    }
}

fn main() {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(e) => { println!("{}", json!({"error": e.to_string()})); continue; } };
        if line.trim().is_empty() { continue; }
        let parsed: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => { println!("{}", json!({"error": e.to_string()})); continue; }
        };
        match run_op(&parsed) {
            Ok(result) => println!("{}", json!({"result": result})),
            Err(e) => println!("{}", json!({"error": e})),
        }
    }
}
