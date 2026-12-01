//! 开机自启注册表：对应 app/autostart.py 的真 Win32 调用。
//! 只读写 HKCU\Software\Microsoft\Windows\CurrentVersion\Run 的值 MagicVideoDaemon。
//! 数据库标志（autostart）由 Python 侧在成功后写，跨语言不共享状态。
use serde_json::json;

pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const ENTRY_NAME: &str = "MagicVideoDaemon";

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn query_value() -> Option<String> {
        let sub = wide(RUN_KEY);
        let name = wide(ENTRY_NAME);
        let mut key: HKEY = std::ptr::null_mut();
        let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, 0x0001 /* KEY_READ */, &mut key) };
        if code != 0 {
            return None;
        }
        let mut kind: u32 = 0;
        let mut size: u32 = 0;
        let q = unsafe { RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
        if q != 0 || size == 0 {
            unsafe { RegCloseKey(key) };
            return None;
        }
        let mut buf = vec![0u8; size as usize + 2];
        let q2 = unsafe { RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, buf.as_mut_ptr(), &mut size) };
        unsafe { RegCloseKey(key) };
        if q2 != 0 {
            return None;
        }
        let units: Vec<u16> = buf.chunks_exact(2).take(size as usize / 2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let s = String::from_utf16_lossy(&units);
        // 对齐 Python bool(value)：只有空串为 False，纯空格 " " 仍算启用。
        if s.is_empty() { None } else { Some(s) }
    }

    pub fn is_enabled() -> bool {
        query_value().is_some()
    }

    /// 返回 (是否成功, 注册表里的命令串, 错误)。
    pub fn enable(command: &str) -> (bool, String, String) {
        let sub = wide(RUN_KEY);
        let name = wide(ENTRY_NAME);
        let value = wide(command);
        let mut key: HKEY = std::ptr::null_mut();
        let code = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER, sub.as_ptr(), 0, std::ptr::null(), 0,
                0x0002 /* KEY_WRITE */, std::ptr::null(), &mut key, std::ptr::null_mut(),
            )
        };
        if code != 0 {
            return (false, String::new(), format!("RegCreateKeyExW 失败：{}", code));
        }
        let bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(value.as_ptr() as *const u8, value.len() * 2)
        };
        let set = unsafe {
            RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, bytes.as_ptr(), (value.len() * 2) as u32)
        };
        unsafe { RegCloseKey(key) };
        if set != 0 {
            return (false, String::new(), format!("RegSetValueExW 失败：{}", set));
        }
        (true, command.to_string(), String::new())
    }

    /// disable：值不存在视为成功（对齐 Python FileNotFoundError -> pass）。
    pub fn disable() -> (bool, String) {
        let sub = wide(RUN_KEY);
        let name = wide(ENTRY_NAME);
        let mut key: HKEY = std::ptr::null_mut();
        let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, 0x0002 /* KEY_WRITE */, &mut key) };
        if code != 0 {
            return (true, String::new()); // 键不存在 = 已禁用
        }
        let del = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        unsafe { RegCloseKey(key) };
        // ERROR_FILE_NOT_FOUND(2) 视为成功
        if del == 0 || del == 2 {
            (true, String::new())
        } else {
            (false, format!("RegDeleteValueW 失败：{}", del))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn is_enabled() -> bool { false }
    pub fn enable(_command: &str) -> (bool, String, String) {
        (false, String::new(), "开机自启仅支持 Windows".to_string())
    }
    pub fn disable() -> (bool, String) {
        (false, "开机自启仅支持 Windows".to_string())
    }
}

pub use imp::{disable, enable, is_enabled};

pub fn status_result(command: &str) -> serde_json::Value {
    json!({"enabled": is_enabled(), "command": command})
}

pub fn enable_result(command: &str) -> serde_json::Value {
    let (ok, cmd, error) = enable(command);
    if ok { json!({"ok": true, "command": cmd}) } else { json!({"ok": false, "error": error}) }
}

pub fn disable_result() -> serde_json::Value {
    let (ok, error) = disable();
    if ok { json!({"ok": true}) } else { json!({"ok": false, "error": error}) }
}
