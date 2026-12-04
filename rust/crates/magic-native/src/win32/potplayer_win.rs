//! PotPlayer 窗口查找与消息收发：对应 app/potplayer.py 的真 Win32 调用。
//! 带超时（SendMessageTimeoutW + SMTO_ABORTIFHUNG），绝不阻塞调用线程。
use serde_json::json;

pub const WM_USER: u32 = 0x0400;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const SMTO_ABORTIFHUNG: u32 = 0x0002;
pub const SEND_TIMEOUT_MS: u32 = 300;
pub const KEYUP_BITS: i32 = -1073741824; // 0xC0000000 有符号
pub const WINDOW_CLASSES: &[&str] = &["PotPlayer64", "PotPlayer", "PotPlayerMini64"];

/// 虚拟键通道的 PostMessageW 三元组，抽成纯函数以便离线单测锁定参数顺序。
/// 对齐 app/potplayer.py::send_key：PostMessageW(hwnd, WM_USER, POT_SEND_VIRTUAL_KEY, vk)。
/// 返回 (msg, wParam, lParam)：
///   msg    = WM_USER (0x0400)
///   wParam = POT_SEND_VIRTUAL_KEY (0x5010)
///   lParam = 虚拟键码 vk
/// 注意：曾把 0x5010 误放进 msg 位置写成 (0x5010, 0, vk)，PotPlayer 不认这条消息，
/// 而 PostMessageW 只要 hwnd 有效就返回非 0——于是「投递成功」是假象，按钮点了没反应。
pub fn virtual_key_post_args(vk: u32) -> (u32, usize, isize) {
    (WM_USER, crate::potplayer::POT_SEND_VIRTUAL_KEY as usize, vk as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_key_message_parameter_order_matches_python() {
        // Python 真机验证版：PostMessageW(target, WM_USER, POT_SEND_VIRTUAL_KEY, vk)
        // 参数错位曾导致倍速/全屏「界面提示成功、播放器毫无变化」。
        let (msg, wparam, lparam) = virtual_key_post_args(0x20); // SPACE
        assert_eq!(msg, 0x0400, "msg 必须是 WM_USER，不能是 0x5010");
        assert_eq!(wparam, 0x5010, "wParam 必须是 POT_SEND_VIRTUAL_KEY");
        assert_eq!(lparam, 0x20, "lParam 必须是虚拟键码");
    }
}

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

    /// 投递 POT_SET_PLAY_STATUS（WM_USER / 0x5007 / status_code）。
    pub fn post_status(hwnd: isize, code: u32, lparam: isize) -> bool {
        if hwnd == 0 { return false; }
        unsafe {
            PostMessageW(hwnd as *mut std::ffi::c_void, WM_USER, code as usize, lparam) != 0
        }
    }

    /// 投递按键：优先虚拟键命令，失败回退 WM_KEYDOWN/WM_KEYUP（带扫描码）。
    ///
    /// 参数顺序必须与 Python 真机验证版 `potplayer.send_key` 逐字一致：
    ///   PostMessageW(hwnd, WM_USER, POT_SEND_VIRTUAL_KEY, vk)
    /// 即 msg=WM_USER(0x0400)、wParam=POT_SEND_VIRTUAL_KEY(0x5010)、lParam=vk。
    /// 曾错误写成 PostMessageW(hwnd, 0x5010, 0, vk)：把命令码塞进 msg 位置，
    /// PotPlayer 根本不认这条消息；而 PostMessageW 只要 hwnd 有效就返回非 0，
    /// 于是「虚拟键通道」永远假成功，倍速/全屏点了界面有提示、播放器毫无变化。
    pub fn post_key(hwnd: isize, vk: u32) -> bool {
        if hwnd == 0 {
            return false;
        }
        let (msg, wparam, lparam) = virtual_key_post_args(vk);
        let via_vk = unsafe {
            PostMessageW(hwnd as *mut std::ffi::c_void, msg, wparam, lparam)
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
    pub fn post_status(_hwnd: isize, _code: u32, _lparam: isize) -> bool { false }
    pub fn post_key(_hwnd: isize, _vk: u32) -> bool { false }
}

pub use imp::{find_window, post_key, post_status, send, window_title};

/// read_status：对齐 app/potplayer.py::read_status 的 10 键结构。
/// 四次 Win32 往返：total/current/play_status + volume(healthy)。
pub fn read_status(cached_hwnd: isize) -> serde_json::Value {
    let hwnd = find_window(cached_hwnd);
    if hwnd == 0 {
        return json!({"available": false, "reason": "PotPlayer 未运行"});
    }
    let title = window_title(hwnd);
    let total = send(hwnd, 0x5002, 0); // POT_GET_TOTAL_TIME
    let position = send(hwnd, 0x5004, 0); // POT_GET_CURRENT_TIME
    let state_code = send(hwnd, 0x5006, 0); // POT_GET_PLAY_STATUS
    let volume = send(hwnd, 0x5000, 0); // POT_GET_VOLUME
    let healthy = crate::potplayer::healthy(volume, state_code);
    crate::potplayer::status_shape(&title, total, position, state_code, hwnd as i64, healthy)
}

/// 投递 WM_COMMAND 菜单命令（对齐 potplayer._post(target, WM_COMMAND, POT_CMD[name])）。
pub fn post_command(hwnd: isize, cmd_id: u32) -> bool {
    #[cfg(windows)]
    {
        if hwnd == 0 { return false; }
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                hwnd as *mut std::ffi::c_void, WM_COMMAND, cmd_id as usize, 0,
            ) != 0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, cmd_id);
        false
    }
}

pub fn find_result(cached_hwnd: isize) -> serde_json::Value {
    json!({"hwnd": find_window(cached_hwnd)})
}

pub fn send_result(hwnd: isize, code: u32, lparam: isize) -> serde_json::Value {
    json!({"value": send(hwnd, code, lparam)})
}
