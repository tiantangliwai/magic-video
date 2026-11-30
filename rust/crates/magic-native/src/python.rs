//! magic-native 的 PyO3 绑定：把纯逻辑底座暴露给 Python 侧对拍 / 可选切换。
//! 真 Win32 调用不在此列（需真机手测）。
use crate::{bluetooth, constants, fileops, potplayer, runtime, theme};
use pyo3::prelude::*;
use serde_json::Value;

fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize::pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn val_to_py(py: Python<'_>, value: Value) -> PyResult<PyObject> {
    to_py(py, &value)
}

// ---- runtime ----
#[pyfunction]
fn main_command(frozen: bool, exe: &str, pythonw: &str, root: &str) -> Vec<String> {
    runtime::main_command(frozen, exe, pythonw, root)
}

#[pyfunction]
fn daemon_command(frozen: bool, exe: &str, pythonw: &str, root: &str) -> Vec<String> {
    runtime::daemon_command(frozen, exe, pythonw, root)
}

#[pyfunction]
fn remote_command(frozen: bool, exe: &str, pythonw: &str) -> Vec<String> {
    runtime::remote_command(frozen, exe, pythonw)
}

#[pyfunction]
fn command_line(parts: Vec<String>) -> String {
    runtime::command_line(&parts)
}

#[pyfunction]
fn autostart_command(frozen: bool, exe: &str, pythonw: &str, root: &str) -> String {
    runtime::autostart_command(frozen, exe, pythonw, root)
}

// ---- potplayer ----
#[pyfunction]
fn py_round_int(x: f64) -> i64 {
    potplayer::py_round_int(x)
}

#[pyfunction]
fn py_round2(x: f64) -> f64 {
    potplayer::py_round2(x)
}

#[pyfunction]
fn parse_media_name(title: &str) -> String {
    potplayer::parse_media_name(title)
}

#[pyfunction]
fn format_seek(ms: i64) -> String {
    potplayer::format_seek(ms)
}

#[pyfunction]
#[pyo3(signature = (action, override_value = None))]
fn binding(action: &str, override_value: Option<&str>) -> String {
    potplayer::binding(action, override_value)
}

#[pyfunction]
#[pyo3(signature = (override_value = None))]
fn speed_step(override_value: Option<&str>) -> f64 {
    potplayer::speed_step(override_value)
}

#[pyfunction]
fn speed_plan(py: Python<'_>, target: &Bound<'_, PyAny>, step: f64) -> PyResult<PyObject> {
    // Python 侧 speed_plan("abc") 走 float() 抛错分支 -> "倍速必须是数字"；
    // 这里用一个不可能由真实入参产生的值之外，直接按原始字符串/数值解析。
    let parsed = target.extract::<f64>().unwrap_or_else(|_| {
        target.extract::<String>().ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(f64::NAN)
    });
    val_to_py(py, potplayer::speed_plan(parsed, step))
}

#[pyfunction]
fn healthy(volume: i64, state: i64) -> bool {
    potplayer::healthy(volume, state)
}

#[pyfunction]
fn state_label(state: i64) -> String {
    potplayer::state_label(state).to_string()
}

#[pyfunction]
fn status_shape(
    py: Python<'_>, title: &str, total: i64, position: i64, state: i64, hwnd: i64, is_healthy: bool,
) -> PyResult<PyObject> {
    val_to_py(py, potplayer::status_shape(title, total, position, state, hwnd, is_healthy))
}

#[pyfunction]
fn play_args(exe: &str, path: &str, position_ms: i64, use_current: bool) -> Vec<String> {
    potplayer::play_args(exe, path, position_ms, use_current)
}

// ---- bluetooth ----
#[pyfunction]
fn is_render_endpoint(endpoint_id: &str) -> bool {
    bluetooth::is_render_endpoint(endpoint_id)
}

#[pyfunction]
#[pyo3(signature = (value = None))]
fn configured_name(value: Option<&str>) -> String {
    bluetooth::configured_name(value)
}

#[pyfunction]
fn error_result(py: Python<'_>, exc: &str) -> PyResult<PyObject> {
    val_to_py(py, bluetooth::error_result(exc))
}

#[pyfunction]
fn probe(py: Python<'_>, target: &str, devices: &str, default_id: &str) -> PyResult<PyObject> {
    let parsed: Value = serde_json::from_str(devices)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let list: Vec<bluetooth::Device> = parsed
        .as_array()
        .map(|a| a.iter().map(bluetooth::Device::from_json).collect())
        .unwrap_or_default();
    val_to_py(py, bluetooth::probe_with(target, &list, default_id))
}

// ---- fileops ----
#[pyfunction]
#[pyo3(signature = (path = None))]
fn is_safe_video_path(py: Python<'_>, path: Option<&str>) -> PyResult<PyObject> {
    let (ok, reason) = fileops::is_safe_video_path(path);
    val_to_py(py, serde_json::json!([ok, reason]))
}

#[pyfunction]
#[pyo3(signature = (path, roots = None, exists = true))]
fn is_safe_directory(
    py: Python<'_>, path: Option<&str>, roots: Option<Vec<String>>, exists: bool,
) -> PyResult<PyObject> {
    let (ok, reason) = fileops::is_safe_directory(path, &roots.unwrap_or_default(), exists);
    val_to_py(py, serde_json::json!([ok, reason]))
}

// ---- theme ----
#[pyfunction]
#[pyo3(signature = (theme = None))]
fn is_dark(theme: Option<&str>) -> bool {
    theme::is_dark(theme)
}

#[pyfunction]
fn unsupported(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, theme::unsupported())
}

#[pyfunction]
fn no_window(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, theme::no_window())
}

#[pyfunction]
fn apply_result(py: Python<'_>, enabled: bool, dark: bool, hwnd: i64) -> PyResult<PyObject> {
    val_to_py(py, theme::apply_result(enabled, dark, hwnd))
}

// ---- constants ----
#[pyfunction]
fn all_constants(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, serde_json::json!({
        "MUTEX_NAME": constants::MUTEX_NAME,
        "DAEMON_MUTEX_NAME": constants::DAEMON_MUTEX_NAME,
        "WINDOW_TITLE": constants::WINDOW_TITLE,
        "ERROR_ALREADY_EXISTS": constants::ERROR_ALREADY_EXISTS,
        "SW_RESTORE": constants::SW_RESTORE,
        "SMTO_ABORTIFHUNG": constants::SMTO_ABORTIFHUNG,
        "WM_USER": potplayer::WM_USER,
        "POT_GET_TOTAL_TIME": potplayer::POT_GET_TOTAL_TIME,
        "POT_GET_CURRENT_TIME": potplayer::POT_GET_CURRENT_TIME,
        "POT_GET_PLAY_STATUS": potplayer::POT_GET_PLAY_STATUS,
        "POT_SET_CURRENT_TIME": potplayer::POT_SET_CURRENT_TIME,
        "POT_SET_PLAY_STATUS": potplayer::POT_SET_PLAY_STATUS,
        "POT_SEND_VIRTUAL_KEY": potplayer::POT_SEND_VIRTUAL_KEY,
        "DWMWA_USE_IMMERSIVE_DARK_MODE": theme::DWMWA_USE_IMMERSIVE_DARK_MODE,
        "DWMWA_USE_IMMERSIVE_DARK_MODE_OLD": theme::DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
        "DWMWA_BORDER_COLOR": theme::DWMWA_BORDER_COLOR,
        "DWMWA_CAPTION_COLOR": theme::DWMWA_CAPTION_COLOR,
        "DWMWA_TEXT_COLOR": theme::DWMWA_TEXT_COLOR,
        "DWMWA_COLOR_DEFAULT": theme::DWMWA_COLOR_DEFAULT,
        "DARK_CAPTION": theme::DARK_CAPTION,
        "DARK_BORDER": theme::DARK_BORDER,
        "DARK_TEXT": theme::DARK_TEXT,
        "DISABLED": bluetooth::DISABLED,
        "SWITCHED": bluetooth::SWITCHED,
        "ACTIVE": bluetooth::ACTIVE,
        "LINK_DOWN": bluetooth::LINK_DOWN,
        "NOT_FOUND": bluetooth::NOT_FOUND,
        "ERROR": bluetooth::ERROR,
    }))
}

// ---- 真 Win32（仅供真机手测 / 诊断，默认不接生产） ----
#[pyfunction]
fn win32_is_windows() -> bool { crate::win32::is_windows() }

#[pyfunction]
fn win32_guard(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::instance::guard_result())
}

#[pyfunction]
fn win32_acquire() -> bool { crate::win32::instance::acquire() }

#[pyfunction]
fn win32_acquire_daemon() -> bool { crate::win32::instance::acquire_daemon() }

#[pyfunction]
#[pyo3(signature = (title = None))]
fn win32_activate(title: Option<&str>) -> bool {
    crate::win32::instance::activate_existing(title.unwrap_or(crate::win32::instance::WINDOW_TITLE))
}

#[pyfunction]
fn win32_registry_status(command: &str, py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::registry::status_result(command))
}

#[pyfunction]
fn win32_registry_enable(command: &str, py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::registry::enable_result(command))
}

#[pyfunction]
fn win32_registry_disable(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::registry::disable_result())
}

#[pyfunction]
fn win32_dwm_apply(hwnd: i64, dark: bool, py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::dwm::apply(hwnd as isize, dark))
}

#[pyfunction]
fn win32_trash(path: &str, py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::shell::trash_result(path))
}

#[pyfunction]
fn win32_find_window(cached: i64) -> i64 {
    crate::win32::potplayer_win::find_window(cached as isize) as i64
}

#[pyfunction]
fn win32_window_title(hwnd: i64) -> String {
    crate::win32::potplayer_win::window_title(hwnd as isize)
}

#[pyfunction]
fn win32_send(hwnd: i64, code: u32, lparam: i64) -> i64 {
    crate::win32::potplayer_win::send(hwnd as isize, code, lparam as isize)
}

#[pyfunction]
fn win32_find_main(require_visible: bool) -> i64 {
    crate::win32::embed::find_main_window(require_visible) as i64
}

#[pyfunction]
fn win32_embed_attach(pot: i64, main: i64, x: i32, y: i32, w: i32, h: i32, py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::embed::attach_locked(pot as isize, main as isize, [x, y, w, h]))
}

#[pyfunction]
fn win32_embed_detach(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::embed::detach_locked())
}

#[pyfunction]
fn win32_embed_status(py: Python<'_>) -> PyResult<PyObject> {
    val_to_py(py, crate::win32::embed::status_locked())
}

#[pymodule]
fn magic_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    // runtime
    m.add_function(wrap_pyfunction!(main_command, m)?)?;
    m.add_function(wrap_pyfunction!(daemon_command, m)?)?;
    m.add_function(wrap_pyfunction!(remote_command, m)?)?;
    m.add_function(wrap_pyfunction!(command_line, m)?)?;
    m.add_function(wrap_pyfunction!(autostart_command, m)?)?;
    // potplayer
    m.add_function(wrap_pyfunction!(py_round_int, m)?)?;
    m.add_function(wrap_pyfunction!(py_round2, m)?)?;
    m.add_function(wrap_pyfunction!(parse_media_name, m)?)?;
    m.add_function(wrap_pyfunction!(format_seek, m)?)?;
    m.add_function(wrap_pyfunction!(binding, m)?)?;
    m.add_function(wrap_pyfunction!(speed_step, m)?)?;
    m.add_function(wrap_pyfunction!(speed_plan, m)?)?;
    m.add_function(wrap_pyfunction!(healthy, m)?)?;
    m.add_function(wrap_pyfunction!(state_label, m)?)?;
    m.add_function(wrap_pyfunction!(status_shape, m)?)?;
    m.add_function(wrap_pyfunction!(play_args, m)?)?;
    // bluetooth
    m.add_function(wrap_pyfunction!(is_render_endpoint, m)?)?;
    m.add_function(wrap_pyfunction!(configured_name, m)?)?;
    m.add_function(wrap_pyfunction!(error_result, m)?)?;
    m.add_function(wrap_pyfunction!(probe, m)?)?;
    // fileops
    m.add_function(wrap_pyfunction!(is_safe_video_path, m)?)?;
    m.add_function(wrap_pyfunction!(is_safe_directory, m)?)?;
    // theme
    m.add_function(wrap_pyfunction!(is_dark, m)?)?;
    m.add_function(wrap_pyfunction!(unsupported, m)?)?;
    m.add_function(wrap_pyfunction!(no_window, m)?)?;
    m.add_function(wrap_pyfunction!(apply_result, m)?)?;
    // constants
    m.add_function(wrap_pyfunction!(all_constants, m)?)?;
    // 真 Win32（真机手测）
    m.add_function(wrap_pyfunction!(win32_is_windows, m)?)?;
    m.add_function(wrap_pyfunction!(win32_guard, m)?)?;
    m.add_function(wrap_pyfunction!(win32_acquire, m)?)?;
    m.add_function(wrap_pyfunction!(win32_acquire_daemon, m)?)?;
    m.add_function(wrap_pyfunction!(win32_activate, m)?)?;
    m.add_function(wrap_pyfunction!(win32_registry_status, m)?)?;
    m.add_function(wrap_pyfunction!(win32_registry_enable, m)?)?;
    m.add_function(wrap_pyfunction!(win32_registry_disable, m)?)?;
    m.add_function(wrap_pyfunction!(win32_dwm_apply, m)?)?;
    m.add_function(wrap_pyfunction!(win32_trash, m)?)?;
    m.add_function(wrap_pyfunction!(win32_find_window, m)?)?;
    m.add_function(wrap_pyfunction!(win32_window_title, m)?)?;
    m.add_function(wrap_pyfunction!(win32_send, m)?)?;
    m.add_function(wrap_pyfunction!(win32_find_main, m)?)?;
    m.add_function(wrap_pyfunction!(win32_embed_attach, m)?)?;
    m.add_function(wrap_pyfunction!(win32_embed_detach, m)?)?;
    m.add_function(wrap_pyfunction!(win32_embed_status, m)?)?;
    Ok(())
}
