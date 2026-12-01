//! PotPlayer 窗口嵌入：对应 app/embedded_player.py 的 attach/detach/restore 状态机。
//! 三条硬约束：失败即降级、HWND 持久化供守护读进度、退出必须 detach 不留孤儿 WS_CHILD。
//! 真 Win32 调用无法离线对拍，只能编译验证 + 真机手测。
use serde_json::json;

pub const GWL_STYLE: i32 = -16;
pub const WS_CHILD: u32 = 0x40000000;
pub const WS_VISIBLE: u32 = 0x10000000;
pub const STYLE_REMOVE: u32 = 0x80000000 | 0x00C00000 | 0x00040000 | 0x00080000 | 0x00020000 | 0x00010000;
pub const SWP_FLAGS: u32 = 0x0020 | 0x0040 | 0x0010; // FRAMECHANGED | SHOWWINDOW | NOACTIVATE
pub const SW_SHOW: i32 = 5;
pub const MAIN_TITLE_HINT: &str = "Magic Video";
pub const DEFAULT_RECT: [i32; 4] = [0, 0, 960, 540];

/// Python 有符号 32 位 LONG 折算（含 WS_POPUP 等高位样式）。
pub fn as_long(value: i64) -> i32 {
    let v = value as u32;
    if v < 0x80000000 { v as i32 } else { (v as i64 - 0x1_0000_0000) as i32 }
}

/// CSS 矩形（JS 传入的 dict）→ 物理像素 [x, y, w, h]，对齐 embedded_player.rect_from_css。
/// DPR 必须在 0.5..=4.0，否则回退 1.0；x/y 裁剪到 0..10000，w>=200/h>=150 且 <=10000。
/// 非 dict / 数值非法 → DEFAULT_RECT。
pub fn rect_from_css(rect: &serde_json::Value, dpr: Option<f64>) -> [i32; 4] {
    let obj = match rect.as_object() {
        Some(o) => o,
        None => return DEFAULT_RECT,
    };
    let num = |names: &[&str]| -> Option<f64> {
        for n in names {
            if let Some(v) = obj.get(*n) {
                if v.is_null() { continue; }
                if let Some(n) = v.as_f64() { return Some(n); }
                if let Some(s) = v.as_str() {
                    if let Ok(n) = s.trim().parse::<f64>() { return Some(n); }
                }
            }
        }
        None
    };
    let scale = match dpr {
        Some(d) if d >= 0.5 && d <= 4.0 => d,
        _ => match num(&["dpr"]) {
            Some(d) if d >= 0.5 && d <= 4.0 => d,
            _ => 1.0,
        },
    };
    let py_round = |x: f64| -> i64 {
        // Python round：half-to-even。
        let f = x.floor();
        let frac = x - f;
        if frac > 0.5 { f as i64 + 1 }
        else if frac < 0.5 { f as i64 }
        else { let i = f as i64; if i % 2 == 0 { i } else { i + 1 } }
    };
    let get = |names: &[&str], default: f64| -> f64 {
        num(names).unwrap_or(default)
    };
    let x = py_round(get(&["x", "left"], 0.0) * scale).clamp(0, 10000) as i32;
    let y = py_round(get(&["y", "top"], 0.0) * scale).clamp(0, 10000) as i32;
    let w = py_round(get(&["w", "width"], 0.0) * scale).clamp(200, 10000) as i32;
    let h = py_round(get(&["h", "height"], 0.0) * scale).clamp(150, 10000) as i32;
    [x, y, w, h]
}

#[derive(Debug, Clone)]
pub struct EmbedState {
    pub attached: bool,
    pub pot_hwnd: isize,
    pub main_hwnd: isize,
    pub orig_style: i64,
    pub orig_parent: isize,
    pub orig_rect: [i32; 4],
    pub rect: [i32; 4],
}

impl Default for EmbedState {
    fn default() -> Self {
        Self {
            attached: false, pot_hwnd: 0, main_hwnd: 0, orig_style: 0,
            orig_parent: 0, orig_rect: DEFAULT_RECT, rect: DEFAULT_RECT,
        }
    }
}

/// 真机窗口操作集合。所有方法失败静默，返回是否成功。
#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetParent, GetWindowLongW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsWindow, IsWindowVisible, SetParent, SetWindowLongW,
        SetWindowPos, ShowWindow,
    };

    pub fn is_window(hwnd: isize) -> bool {
        hwnd != 0 && unsafe { IsWindow(hwnd as *mut std::ffi::c_void) } != 0
    }

    pub fn window_rect(hwnd: isize) -> [i32; 4] {
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetWindowRect(hwnd as *mut std::ffi::c_void, &mut rect) } == 0 {
            return DEFAULT_RECT;
        }
        [
            rect.left, rect.top,
            (rect.right - rect.left).max(320),
            (rect.bottom - rect.top).max(240),
        ]
    }

    /// 按 PID + 标题找主窗口（不访问 window.native，避免 COM 反射）。
    pub fn find_main_window(require_visible: bool) -> isize {
        struct Ctx { pid: u32, require_visible: bool, hit: isize }
        unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> i32 {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut owner: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut owner);
            if owner != ctx.pid { return 1; }
            if ctx.require_visible && IsWindowVisible(hwnd) == 0 { return 1; }
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 256);
            let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if title.contains(MAIN_TITLE_HINT) {
                ctx.hit = hwnd as isize;
                return 0; // 找到即停止
            }
            1
        }
        let mut ctx = Ctx {
            pid: unsafe { GetCurrentProcessId() },
            require_visible,
            hit: 0,
        };
        unsafe {
            EnumWindows(Some(collect), &mut ctx as *mut Ctx as LPARAM);
        }
        ctx.hit
    }

    fn restore(hwnd: isize, state: &EmbedState) {
        if hwnd == 0 { return; }
        unsafe {
            SetParent(hwnd as *mut std::ffi::c_void, std::ptr::null_mut());
            SetWindowLongW(hwnd as *mut std::ffi::c_void, GWL_STYLE, as_long(state.orig_style));
            let [x, y, w, h] = state.orig_rect;
            SetWindowPos(hwnd as *mut std::ffi::c_void, std::ptr::null_mut(), x, y, w, h, SWP_FLAGS);
            ShowWindow(hwnd as *mut std::ffi::c_void, SW_SHOW);
        }
    }

    /// attach：把 PotPlayer 变成主窗口子窗口并摆到 rect。
    /// 返回 (成功, 是否复用, 错误)。
    pub fn attach(state: &mut EmbedState, pot_hwnd: isize, main_hwnd: isize, rect: [i32; 4]) -> (bool, bool, String) {
        if pot_hwnd == 0 || main_hwnd == 0 {
            return (false, false, "缺少播放器或主窗口句柄".to_string());
        }
        if !is_window(pot_hwnd) || !is_window(main_hwnd) {
            return (false, false, "窗口句柄已失效".to_string());
        }
        if state.attached && state.pot_hwnd == pot_hwnd {
            state.rect = rect;
            unsafe { SetWindowPos(pot_hwnd as *mut std::ffi::c_void, std::ptr::null_mut(), rect[0], rect[1], rect[2], rect[3], SWP_FLAGS); }
            return (true, true, String::new());
        }
        if state.attached {
            restore(state.pot_hwnd, state);
        }
        let orig_style = unsafe { GetWindowLongW(pot_hwnd as *mut std::ffi::c_void, GWL_STYLE) } as i64 as u32 as i64;
        let orig_parent = unsafe { GetParent(pot_hwnd as *mut std::ffi::c_void) } as isize;
        let orig_rect = window_rect(pot_hwnd);
        let new_style = (orig_style as u32 | WS_CHILD | WS_VISIBLE) & !STYLE_REMOVE;
        unsafe {
            SetWindowLongW(pot_hwnd as *mut std::ffi::c_void, GWL_STYLE, as_long(new_style as i64));
            SetParent(pot_hwnd as *mut std::ffi::c_void, main_hwnd as *mut std::ffi::c_void);
            if GetParent(pot_hwnd as *mut std::ffi::c_void) as isize != main_hwnd {
                state.orig_style = orig_style;
                state.orig_rect = orig_rect;
                restore(pot_hwnd, state);
                return (false, false, "OSError: SetParent 未生效".to_string());
            }
            let moved = SetWindowPos(pot_hwnd as *mut std::ffi::c_void, std::ptr::null_mut(), rect[0], rect[1], rect[2], rect[3], SWP_FLAGS);
            if moved == 0 {
                state.orig_style = orig_style;
                state.orig_rect = orig_rect;
                restore(pot_hwnd, state);
                return (false, false, "OSError: SetWindowPos 失败".to_string());
            }
        }
        *state = EmbedState {
            attached: true, pot_hwnd, main_hwnd, orig_style,
            orig_parent, orig_rect, rect,
        };
        (true, false, String::new())
    }

    /// detach：还原为独立窗口并清状态。
    pub fn detach(state: &mut EmbedState) -> bool {
        if !state.attached {
            return false;
        }
        let hwnd = state.pot_hwnd;
        restore(hwnd, state);
        *state = EmbedState::default();
        true
    }

    pub fn sync(state: &mut EmbedState, rect: [i32; 4]) -> (bool, bool) {
        if !state.attached {
            return (false, false);
        }
        if !is_window(state.pot_hwnd) {
            detach(state);
            return (false, true);
        }
        state.rect = rect;
        unsafe { SetWindowPos(state.pot_hwnd as *mut std::ffi::c_void, std::ptr::null_mut(), rect[0], rect[1], rect[2], rect[3], SWP_FLAGS); }
        (true, false)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn is_window(_hwnd: isize) -> bool { false }
    pub fn window_rect(_hwnd: isize) -> [i32; 4] { DEFAULT_RECT }
    pub fn find_main_window(_require_visible: bool) -> isize { 0 }
    pub fn attach(_state: &mut EmbedState, _p: isize, _m: isize, _r: [i32; 4]) -> (bool, bool, String) {
        (false, false, "当前系统不支持 Win32 窗口嵌入".to_string())
    }
    pub fn detach(_state: &mut EmbedState) -> bool { false }
    pub fn sync(_state: &mut EmbedState, _r: [i32; 4]) -> (bool, bool) { (false, false) }
}

pub use imp::{attach, detach, find_main_window, is_window, sync, window_rect};

use std::sync::{Mutex, OnceLock};
static STATE: OnceLock<Mutex<EmbedState>> = OnceLock::new();

fn state() -> &'static Mutex<EmbedState> {
    STATE.get_or_init(|| Mutex::new(EmbedState::default()))
}

/// 线程安全的 attach（内部加锁）。
pub fn attach_locked(pot_hwnd: isize, main_hwnd: isize, rect: [i32; 4]) -> serde_json::Value {
    let mut guard = match state().lock() {
        Ok(g) => g,
        Err(_) => return json!({"ok": false, "error": "状态锁不可用"}),
    };
    let (ok, reused, error) = attach(&mut guard, pot_hwnd, main_hwnd, rect);
    if ok {
        json!({"ok": true, "reused": reused, "hwnd": pot_hwnd, "rect": rect})
    } else {
        json!({"ok": false, "error": error})
    }
}

pub fn detach_locked() -> serde_json::Value {
    let mut guard = match state().lock() {
        Ok(g) => g,
        Err(_) => return json!({"ok": false, "was_attached": false}),
    };
    let was = detach(&mut guard);
    json!({"ok": true, "was_attached": was})
}

pub fn status_locked() -> serde_json::Value {
    let guard = match state().lock() {
        Ok(g) => g,
        Err(_) => return json!({"attached": false}),
    };
    json!({"attached": guard.attached, "pot_hwnd": guard.pot_hwnd})
}

/// 线程安全的 sync（对齐 embedded_player.sync 的返回 dict）。
pub fn sync_locked(rect: [i32; 4]) -> serde_json::Value {
    let mut guard = match state().lock() {
        Ok(g) => g,
        Err(_) => return json!({"ok": false, "error": "当前没有内嵌播放器"}),
    };
    if !guard.attached || guard.pot_hwnd == 0 {
        return json!({"ok": false, "error": "当前没有内嵌播放器"});
    }
    if !is_window(guard.pot_hwnd) {
        let _ = detach(&mut guard);
        return json!({"ok": false, "error": "播放器窗口已关闭"});
    }
    let (ok, attached) = sync(&mut guard, rect);
    guard.rect = rect;
    json!({"ok": ok, "hwnd": guard.pot_hwnd, "rect": rect, "attached": attached})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rect_from_css_scale_and_clamp() {
        let r = rect_from_css(&json!({"x":100, "y":50, "w":300, "h":200}), Some(2.0));
        assert_eq!(r, [200, 100, 600, 400]);
        // w/h 低于下限被抬到 200/150
        let r = rect_from_css(&json!({"x":-5, "y":0, "w":10, "h":10}), Some(1.0));
        assert_eq!(r, [0, 0, 200, 150]);
        // 非法 DPR 回退 1.0
        let r = rect_from_css(&json!({"x":10, "y":10, "w":300, "h":200, "dpr":9}), None);
        assert_eq!(r, [10, 10, 300, 200]);
    }

    #[test]
    fn rect_from_css_invalid() {
        assert_eq!(rect_from_css(&json!("bad"), None), DEFAULT_RECT);
        assert_eq!(as_long(0x80000000u32 as i64), i32::MIN);
        assert_eq!(as_long(0x40000000), 0x40000000i32);
    }
}
