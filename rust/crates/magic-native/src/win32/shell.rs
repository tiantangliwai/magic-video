//! 回收站删除：对应 app/file_ops.py::_shell_trash 的真 Win32 调用。
//! 硬约束：只进回收站（FOF_ALLOWUNDO），失败即失败，绝不永久删除。
use serde_json::json;

const FO_DELETE: u32 = 0x0003;
const FOF_SILENT: u16 = 0x0004;
const FOF_NOCONFIRMATION: u16 = 0x0010;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOERRORUI: u16 = 0x0400;
const TRASH_FLAGS: u16 = FOF_SILENT | FOF_NOCONFIRMATION | FOF_ALLOWUNDO | FOF_NOERRORUI;

/// 把单个文件移入回收站，返回 (成功, 原因)。永不降级为永久删除。
#[cfg(windows)]
pub fn trash_file(path: &str) -> (bool, String) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, SHFILEOPSTRUCTW};

    let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
    wide.push(0); // 路径本身 NUL 结尾
    wide.push(0); // pFrom 列表双 NUL 结尾

    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.hwnd = std::ptr::null_mut();
    op.wFunc = FO_DELETE;
    op.pFrom = wide.as_ptr();
    op.pTo = std::ptr::null();
    op.fFlags = TRASH_FLAGS;
    op.fAnyOperationsAborted = 0;
    op.hNameMappings = std::ptr::null_mut();
    op.lpszProgressTitle = std::ptr::null();

    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return (false, format!("回收站操作失败（错误码 {}）", code));
    }
    if op.fAnyOperationsAborted != 0 {
        return (false, "回收站操作被取消，文件未删除".to_string());
    }
    (true, String::new())
}

#[cfg(not(windows))]
pub fn trash_file(_path: &str) -> (bool, String) {
    (false, "移入回收站仅支持 Windows".to_string())
}

pub fn trash_result(path: &str) -> serde_json::Value {
    let (ok, error) = trash_file(path);
    if ok { json!({"ok": true, "error": ""}) } else { json!({"ok": false, "error": error}) }
}
