//! 蓝牙音箱探测的纯决策层：对应 app/bluetooth.py::probe。
//!
//! PyCaw/COM 设备枚举是外部依赖，由调用方（CLI/PyO3 mock）以 JSON 设备列表注入；
//! 本模块只做「渲染端点过滤 + 子串匹配 + Active 优先 + 默认设备比较」的纯判定，
//! 不触碰真实音频设备，也不需要 COM。
use serde_json::{json, Value};

pub const DISABLED: &str = "disabled";
pub const SWITCHED: &str = "switched";
pub const ACTIVE: &str = "active";
pub const LINK_DOWN: &str = "link_down";
pub const NOT_FOUND: &str = "not_found";
pub const ERROR: &str = "error";

/// CoreAudio 渲染端点 id 形如 {0.0.0....}；{0.0.1....} 是 capture。
pub fn is_render_endpoint(endpoint_id: &str) -> bool {
    endpoint_id.starts_with("{0.0.0.")
}

#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    pub friendly: String,
    pub state: String,
}

impl Device {
    pub fn from_json(v: &Value) -> Self {
        Self {
            id: v.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            friendly: v.get("friendly").and_then(Value::as_str).unwrap_or("").to_string(),
            state: v.get("state").and_then(Value::as_str).unwrap_or("").to_string(),
        }
    }
}

/// 探测目标音箱并判定状态。设备列表与默认设备 id 由调用方注入。
/// 返回 {status, device, message, action}；不真的切默认设备（那属于真机切片）。
pub fn probe_with(target: &str, devices: &[Device], default_id: &str) -> Value {
    if target.is_empty() {
        return json!({"status": DISABLED, "device": "", "message": "", "action": ""});
    }
    let needle = target.to_lowercase();
    let mut candidates: Vec<&Device> = devices
        .iter()
        .filter(|d| is_render_endpoint(&d.id) && d.friendly.to_lowercase().contains(&needle))
        .collect();
    if candidates.is_empty() {
        return json!({
            "status": NOT_FOUND,
            "device": "",
            "action": "open_settings",
            "message": format!(
                "系统里没看到「{}」，可能是设备未开机或蓝牙未连接；若已连接请核对设置里的设备名",
                target
            ),
        });
    }
    // Active 优先，稳定排序（与 Python list.sort 一致）。
    candidates.sort_by_key(|d| if d.state == "active" { 0i64 } else { 1i64 });
    let dev = candidates[0];
    if dev.state != "active" {
        return json!({
            "status": LINK_DOWN,
            "device": dev.friendly,
            "action": "open_settings",
            "message": format!("蓝牙音箱「{}」当前未连接，请在系统蓝牙设置里连接", dev.friendly),
        });
    }
    if !default_id.is_empty() && default_id == dev.id {
        return json!({
            "status": ACTIVE,
            "device": dev.friendly,
            "action": "",
            "message": format!("已在使用「{}」", dev.friendly),
        });
    }
    json!({
        "status": SWITCHED,
        "device": dev.friendly,
        "action": "",
        "message": format!("已切回蓝牙音箱「{}」", dev.friendly),
    })
}

/// configured_name 的纯判定：str(value or "").strip()。
pub fn configured_name(value: Option<&str>) -> String {
    value.unwrap_or("").trim().to_string()
}

/// COM 异常时的降级结果：error 分支的 message。
pub fn error_result(exc_type: &str) -> Value {
    json!({
        "status": ERROR,
        "device": "",
        "action": "",
        "message": format!("蓝牙设备检测不可用：{}", exc_type),
    })
}
