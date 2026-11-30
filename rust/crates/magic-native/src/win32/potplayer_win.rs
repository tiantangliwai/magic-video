//! PotPlayer 窗口查找与消息收发：对应 app/potplayer.py 的真 Win32 调用。
//! 带超时（SendMessageTimeoutW + SMTO_ABORTIFHUNG），绝不阻塞调用线程。
use serde_json::json;

pub const WM_USER: u32 = 0x0400;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const SMTO_ABORTIFHUNG: u32 = 0x0002;
pub const SEND_TIMEOUT_MS: u32 = 300;
pub const KEYUP_BITS: i32 = -1073741824; // 0xC0000000 有符号
pub const WINDOW_CLASSES: &[&str] = &["PotPlayer64", "PotPlayer", "PotPlayerMini64"];

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_VSC};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetClassNameW, GetWindowTextW, IsWindow, PostMessageW, SendMessageTimeoutW,
    };

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn class_name(hwnd: isize) -> String {
        if hwnd == 0 {
            return String::new();
        }
        let mut buf = [0u16; 256];
        let n = unsafe { GetClassNameW(hwnd as *mut std::ffi::c_void, buf.as_mut_ptr(), 256) };
        if n <= 0 { String::new() } else { String::from_utf16_lossy(&buf[..n as usize]) }
    }

    pub fn find_window(cached_hwnd: isize) -> isize {
        for cls in WINDOW_CLASSES {
            let w = wide(cls);
            let hwnd: HWND = unsafe { FindWindowW(w.as_ptr(), std::ptr::null()) };
            if !hwnd.is_null() {
                return hwnd as isize;
            }
        }
        // 子窗口回退：确认还在、类名仍合法。
        if cached_hwnd != 0 && unsafe { IsWindow(cached_hwnd as *mut std::ffi::c_void) } != 0 {
            let cls = class_name(cached_hwnd);
            if WINDOW_CLASSES.contains(&cls.as_str()) {
                return cached_hwnd;
            }
        }
        0
    }

    pub fn window_title(hwnd: isize) -> String {
        if hwnd == 0 {
            return String::new();
        }
        let mut buf = [0u16; 2048];
        let n = unsafe { GetWindowTextW(hwnd as *mut std::ffi::c_void, buf.as_mut_ptr(), 2048) };
        if n <= 0 { String::new() } else { String::from_utf16_lossy(&buf[..n as usize]) }
    }

    /// 读一次状态，带 300ms 超时；失败/超时返回 0。
    pub fn send(hwnd: isize, code: u32, lparam: isize) -> i64 {
        if hwnd == 0 {
            return 0;
        }
        let mut result: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd as *mut std::ffi::c_void, WM_USER, code as WPARAM, lparam as LPARAM,
                SMTO_ABORTIFHUNG, SEND_TIMEOUT_MS, &mut result,
            )
        };
        if ok == 0 { 0 } else { result as i64 }
    }

    /// 投递按键：优先虚拟键命令，失败回退 WM_KEYDOWN/WM_KEYUP（带扫描码）。
    pub fn post_key(hwnd: isize, vk: u32) -> bool {
        if hwnd == 0 {
            return false;
        }
        // POT_SEND_VIRTUAL_KEY = 0x5010
        let via_vk = unsafe {
            PostMessageW(hwnd as *mut std::ffi::c_void, 0x5010, 0, vk as LPARAM)
        };
        if via_vk != 0 {
            return true;
        }
        let scan = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) } as isize;
        let down = (scan << 16) | 1;
        let up = (scan << 16) | (KEYUP_BITS as isize) | 1;
        unsafe {
            PostMessageW(hwnd as *mut std::ffi::c_void, WM_KEYDOWN, vk as WPARAM, down as LPARAM);
            PostMessageW(hwnd as *mut std::ffi::c_void, WM_KEYUP, vk as WPARAM, up as LPARAM) != 0
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn find_window(_cached_hwnd: isize) -> isize { 0 }
    pub fn window_title(_hwnd: isize) -> String { String::new() }
    pub fn send(_hwnd: isize, _code: u32, _lparam: isize) -> i64 { 0 }
    pub fn post_key(_hwnd: isize, _vk: u32) -> bool { false }
}

pub use imp::{find_window, post_key, send, window_title};

pub fn find_result(cached_hwnd: isize) -> serde_json::Value {
    json!({"hwnd": find_window(cached_hwnd)})
}

pub fn send_result(hwnd: isize, code: u32, lparam: isize) -> serde_json::Value {
    json!({"value": send(hwnd, code, lparam)})
}
