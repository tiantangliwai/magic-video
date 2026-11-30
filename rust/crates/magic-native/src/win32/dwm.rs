//! DWM 原生标题栏主题：对应 app/theme_native.py::_set / apply 的真 Win32 调用。
//! 任何失败静默降级；attr 20 失败回退 19。
use serde_json::json;

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;
pub const DWMWA_BORDER_COLOR: u32 = 34;
pub const DWMWA_CAPTION_COLOR: u32 = 35;
pub const DWMWA_TEXT_COLOR: u32 = 36;
pub const DWMWA_COLOR_DEFAULT: u32 = 0xFFFFFFFF;
pub const DARK_CAPTION: u32 = 0x002B221E;
pub const DARK_BORDER: u32 = 0x00473A33;
pub const DARK_TEXT: u32 = 0x00F2EBE8;

/// 写一个 4 字节 DWM 属性；HRESULT 非 0 视为不支持。
#[cfg(windows)]
fn set_attr(hwnd: isize, attr: u32, value: u32) -> bool {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    if hwnd == 0 {
        return false;
    }
    let payload = value;
    let hr: i32 = unsafe { DwmSetWindowAttribute(hwnd as *mut std::ffi::c_void, attr, &payload as *const u32 as *const _, 4) };
    hr == 0
}

#[cfg(not(windows))]
fn set_attr(_hwnd: isize, _attr: u32, _value: u32) -> bool { false }

/// apply 的真机实现：给定 hwnd 与 dark，写 DWM 属性，返回与 Python 同构的 dict。
pub fn apply(hwnd: isize, dark: bool) -> serde_json::Value {
    if hwnd == 0 {
        return json!({"ok": false, "error": "找不到主窗口句柄"});
    }
    let flag = if dark { 1u32 } else { 0u32 };
    let enabled = set_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, flag)
        || set_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE_OLD, flag);
    if dark {
        set_attr(hwnd, DWMWA_CAPTION_COLOR, DARK_CAPTION);
        set_attr(hwnd, DWMWA_BORDER_COLOR, DARK_BORDER);
        set_attr(hwnd, DWMWA_TEXT_COLOR, DARK_TEXT);
    } else {
        set_attr(hwnd, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT);
        set_attr(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT);
        set_attr(hwnd, DWMWA_TEXT_COLOR, DWMWA_COLOR_DEFAULT);
    }
    json!({
        "ok": enabled,
        "dark": dark,
        "hwnd": hwnd,
        "error": if enabled { "" } else { "DWM 沉浸式深色模式不可用" },
    })
}
