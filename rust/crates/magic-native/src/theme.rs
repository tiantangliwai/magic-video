//! 主题状态与 DWM 颜色常量的纯逻辑层：对应 app/theme_native.py。
//! DwmSetWindowAttribute 是真机切片；这里只做主题状态判定与颜色常量。
use serde_json::{json, Value};

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: i64 = 20;
pub const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: i64 = 19;
pub const DWMWA_BORDER_COLOR: i64 = 34;
pub const DWMWA_CAPTION_COLOR: i64 = 35;
pub const DWMWA_TEXT_COLOR: i64 = 36;
pub const DWMWA_COLOR_DEFAULT: i64 = 0xFFFFFFFF;

// COLORREF 0x00BBGGRR
pub const DARK_CAPTION: i64 = 0x002B221E;
pub const DARK_BORDER: i64 = 0x00473A33;
pub const DARK_TEXT: i64 = 0x00F2EBE8;

/// set_theme_state 的纯判定：str(theme or "").strip().lower() == "dark"。
pub fn is_dark(theme: Option<&str>) -> bool {
    theme.unwrap_or("").trim().to_lowercase() == "dark"
}

/// 非 Windows / DWM 不可用时的 apply 降级结果。
pub fn unsupported() -> Value {
    json!({"ok": false, "error": "当前系统不支持 DWM 标题栏主题"})
}

/// 找不到主窗口时的 apply 降级结果。
pub fn no_window() -> Value {
    json!({"ok": false, "error": "找不到主窗口句柄"})
}

/// apply 结果组装（给定 DWM 是否写入成功）。
pub fn apply_result(enabled: bool, dark: bool, hwnd: i64) -> Value {
    json!({
        "ok": enabled,
        "dark": dark,
        "hwnd": hwnd,
        "error": if enabled { "" } else { "DWM 沉浸式深色模式不可用" },
    })
}
