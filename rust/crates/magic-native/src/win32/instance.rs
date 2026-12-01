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

    // 进程生命周期内持有句柄（提前 CloseHandle 会让互斥体失效）。
    // 同时记住「本次是否抢到」：Python 每次都重新 CreateMutexW，但已抢到的进程
    // 重复调用必须仍返回 true；失败那次也必须记住 false，不能因 slot 已 set 就误判可启动。
    static HELD: OnceLock<(isize, bool)> = OnceLock::new();
    static DAEMON_HELD: OnceLock<(isize, bool)> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn acquire_mutex(name: &str, slot: &'static OnceLock<(isize, bool)>) -> bool {
        if let Some((_, acquired)) = slot.get() {
            return *acquired;
        }
        let w = wide(name);
        let handle: HANDLE = unsafe { CreateMutexW(std::ptr::null(), 0, w.as_ptr()) };
        let err = unsafe { GetLastError() };
        let acquired = err != ERROR_ALREADY_EXISTS;
        // handle 无论成功失败都保活：失败时它指向已有互斥体，持有它无副作用；
        // 关键是记住 acquired，避免重复调用误判。
        let _ = slot.set((handle as isize, acquired));
        acquired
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
