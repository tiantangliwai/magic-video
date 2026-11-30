//! magic-db 对拍 CLI：每行一条 JSON 操作，输出一行 {"result": ...} 或 {"error": ...}。
//! 只在调用方显式传入的临时库路径上操作，绝不自行解析真实库路径。
use magic_db::{
    all_settings, checkpoint, executemany, execute, get_int, get_setting, init_db, is_busy_message,
    now, reset_state, row, rows, scalar, set_setting, write_count,
};
use serde_json::{json, Map, Value};
use std::io::{self, BufRead};

fn arg_str(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing string arg: {}", key))
}

fn arg_params(v: &Value, key: &str) -> Result<Vec<Value>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.clone()),
        _ => Err(format!("{} must be array", key)),
    }
}

fn value_py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(b) => if *b { "True".to_string() } else { "False".to_string() },
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}

fn arg_defaults(v: &Value) -> Result<std::collections::HashMap<String, String>, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(Value::Object(map)) = v.get("defaults") {
        for (key, value) in map {
            out.insert(key.clone(), value_py_str(value));
        }
    }
    Ok(out)
}

fn arg_defaults_json(v: &Value) -> Result<std::collections::HashMap<String, Value>, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(Value::Object(map)) = v.get("defaults") {
        for (key, value) in map {
            out.insert(key.clone(), value.clone());
        }
    }
    Ok(out)
}

fn run_op(v: &Value) -> Result<Value, String> {
    let op = arg_str(v, "op")?;
    match op.as_str() {
        "reset" => {
            reset_state();
            Ok(Value::Null)
        }
        "now" => Ok(Value::String(now())),
        "is_busy" => Ok(Value::Bool(is_busy_message(&arg_str(v, "message")?))),
        "write_count" => Ok(Value::Number(write_count().into())),
        "init_db" => {
            init_db(&arg_str(v, "path")?, &arg_defaults(v)?).map(|_| Value::Null)
        }
        "rows" => {
            let out = rows(&arg_str(v, "path")?, &arg_str(v, "sql")?, &arg_params(v, "params")?)?;
            Ok(serde_json::to_value(out).map_err(|e| e.to_string())?)
        }
        "row" => {
            let out = row(&arg_str(v, "path")?, &arg_str(v, "sql")?, &arg_params(v, "params")?)?;
            Ok(serde_json::to_value(out).map_err(|e| e.to_string())?)
        }
        "scalar" => scalar(&arg_str(v, "path")?, &arg_str(v, "sql")?, &arg_params(v, "params")?),
        "execute" => {
            let n = execute(&arg_str(v, "path")?, &arg_str(v, "sql")?, &arg_params(v, "params")?)?;
            Ok(Value::Number(n.into()))
        }
        "executemany" => {
            let payload: Vec<Vec<Value>> = match v.get("payload") {
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|item| item.as_array().cloned().ok_or_else(|| "payload row must be array".to_string()))
                    .collect::<Result<Vec<_>, _>>()?,
                _ => Vec::new(),
            };
            let n = executemany(&arg_str(v, "path")?, &arg_str(v, "sql")?, &payload)?;
            Ok(Value::Number(n.into()))
        }
        "get_setting" => {
            let default = v.get("default").cloned().unwrap_or(Value::Null);
            let out = get_setting(
                &arg_str(v, "path")?,
                &arg_str(v, "key")?,
                Some(&default),
                &arg_defaults(v)?,
            )?;
            Ok(out.map(Value::String).unwrap_or(Value::Null))
        }
        "get_int" => {
            let default = v.get("default").and_then(Value::as_i64).unwrap_or(0);
            let n = get_int(&arg_str(v, "path")?, &arg_str(v, "key")?, default, &arg_defaults(v)?)?;
            Ok(Value::Number(n.into()))
        }
        "set_setting" => {
            set_setting(
                &arg_str(v, "path")?,
                &arg_str(v, "key")?,
                &value_py_str(v.get("value").unwrap_or(&Value::Null)),
            )
            .map(|_| Value::Null)
        }
        "all_settings" => {
            let map = all_settings(&arg_str(v, "path")?, &arg_defaults_json(v)?)?;
            let mut obj = Map::new();
            for (k, value) in map {
                obj.insert(k, value);
            }
            Ok(Value::Object(obj))
        }
        "checkpoint" => {
            let mode = v.get("mode").and_then(Value::as_str).unwrap_or("TRUNCATE");
            checkpoint(&arg_str(v, "path")?, mode);
            Ok(Value::Null)
        }
        _ => Err(format!("unknown op: {}", op)),
    }
}

fn main() {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(s) => s,
            Err(e) => {
                println!("{}", json!({"error": e.to_string()}));
                continue;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let payload: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                println!("{}", json!({"error": e.to_string()}));
                continue;
            }
        };
        let output = match run_op(&payload) {
            Ok(result) => json!({"result": result}),
            Err(error) => json!({"error": error}),
        };
        println!("{}", output);
    }
}
