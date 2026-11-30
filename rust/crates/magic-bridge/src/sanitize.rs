//! 脱敏：逐字复刻 app/remote_server.py 的 sanitize_app_info(L127-133) 与
//! call_api 里 get_settings 的二次兜底 pop(L147-151)。
//! 手机端绝不能拿到本机路径 / token / 守护命令。
use serde_json::{json, Map, Value};

/// 只保留手机端确实会用的字段，去掉本机路径与运行时信息。
pub fn sanitize_app_info(info: &Value) -> Value {
    let s = |k: &str| -> String {
        info.get(k).and_then(Value::as_str).unwrap_or("").to_string()
    };
    let theme = match info.get("theme").and_then(Value::as_str) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => "light".to_string(),
    };
    let poster_columns = info.get("poster_columns")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| {
            // Python int(info.get("poster_columns") or 0)：字符串数字也要接受
            info.get("poster_columns").and_then(Value::as_str)
                .and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0)
        });
    json!({
        "version": s("version"),
        "theme": theme,
        "poster_columns": poster_columns,
    })
}

/// get_settings 二次兜底：pop 掉这些键，即便 Api 端忘了脱敏也不外泄。
pub const SETTINGS_STRIP_KEYS: &[&str] = &[
    "db_path", "autostart_command", "app_dir", "potplayer", "python", "remote_token",
];

pub fn sanitize_settings(settings: &Value) -> Value {
    let mut obj: Map<String, Value> = match settings {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    for key in SETTINGS_STRIP_KEYS {
        obj.remove(*key);
    }
    Value::Object(obj)
}

/// 按方法名选择脱敏策略；返回 None 表示不脱敏。
pub fn sanitize(name: &str, result: &Value) -> Option<Value> {
    match name {
        "get_app_info" if result.is_object() => Some(sanitize_app_info(result)),
        "get_settings" if result.is_object() => Some(sanitize_settings(result)),
        _ => None,
    }
}
