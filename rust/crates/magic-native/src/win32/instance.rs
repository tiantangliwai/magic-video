//! 单实例保护：对应 app/single_instance.py 的真 Win32 调用。
//! 句柄必须在进程生命周期内持有，提前释放会让互斥体失效。
use serde_json::json;

pub const MUTEX_NAME: &str = "Local\\MagicVideo_SingleInstance_v1";
pub const DAEMON_MUTEX_NAME: &str = "Local\\MagicVideo_Daemon_v1";
pub const WINDOW_TITLE: &str = "Magic Video";
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const SW_RESTORE: i32 = 9;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{GetLastError, HANDLE, HWND};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow,
    };

    // 进程生命周期内持有；OnceLock 保证只抢一次。
    static HELD: OnceLock<isize> = OnceLock::new();
    static DAEMON_HELD: OnceLock<isize> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn acquire_mutex(name: &str, slot: &'static OnceLock<isize>) -> bool {
        if slot.get().is_some() {
            // 已在本进程抢过：互斥体仍持有，重复调用视为已有实例之外的语义不重复抢。
            return true;
        }
        let w = wide(name);
        let handle: HANDLE = unsafe { CreateMutexW(std::ptr::null(), 0, w.as_ptr()) };
        let _ = slot.set(handle as isize);
        let err = unsafe { GetLastError() };
        err != ERROR_ALREADY_EXISTS
    }

    pub fn acquire() -> bool {
        acquire_mutex(MUTEX_NAME, &HELD)
    }

    pub fn acquire_daemon() -> bool {
        acquire_mutex(DAEMON_MUTEX_NAME, &DAEMON_HELD)
    }

    pub fn activate_existing(title: &str) -> bool {
        let w = wide(title);
        let hwnd: HWND = unsafe { FindWindowW(std::ptr::null(), w.as_ptr()) };
        if hwnd.is_null() {
            return false;
        }
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd) != 0
        }
    }

    pub fn guard() -> bool {
        if acquire() {
            true
        } else {
            activate_existing(WINDOW_TITLE);
            false
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn acquire() -> bool { true }
    pub fn acquire_daemon() -> bool { true }
    pub fn activate_existing(_title: &str) -> bool { false }
    pub fn guard() -> bool { true }
}

pub use imp::{acquire, acquire_daemon, activate_existing, guard};

/// 结构化结果（供 PyO3 / 诊断用），对齐 Python 返回约定。
pub fn guard_result() -> serde_json::Value {
    json!({"ok": guard()})
}
