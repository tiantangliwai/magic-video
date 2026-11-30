//! magic-bridge 的 PyO3 绑定：把桥接契约层暴露给 Python 侧对拍 / 阶段 7 接入。
//! 实际业务方法执行仍走 Python sidecar；这里只做白名单 + 脱敏 + 响应封装。
use crate::{allowlist, contract, sanitize};
use pyo3::prelude::*;
use serde_json::Value;

fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize::pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn from_json(s: &str) -> PyResult<Value> {
    serde_json::from_str(s).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[pyfunction]
fn is_allowed(name: &str) -> bool { allowlist::is_allowed(name) }

#[pyfunction]
fn is_read(name: &str) -> bool { allowlist::is_read(name) }

#[pyfunction]
fn is_write(name: &str) -> bool { allowlist::is_write(name) }

#[pyfunction]
fn all_sorted() -> Vec<String> { allowlist::all_sorted() }

#[pyfunction]
fn read_sorted() -> Vec<String> {
    let mut v: Vec<String> = allowlist::READ_METHODS.iter().map(|s| s.to_string()).collect();
    v.sort(); v
}

#[pyfunction]
fn write_sorted() -> Vec<String> {
    let mut v: Vec<String> = allowlist::WRITE_METHODS.iter().map(|s| s.to_string()).collect();
    v.sort(); v
}

#[pyfunction]
fn sanitize_app_info(py: Python<'_>, info_json: &str) -> PyResult<PyObject> {
    let v = from_json(info_json)?;
    to_py(py, &sanitize::sanitize_app_info(&v))
}

#[pyfunction]
fn sanitize_settings(py: Python<'_>, settings_json: &str) -> PyResult<PyObject> {
    let v = from_json(settings_json)?;
    to_py(py, &sanitize::sanitize_settings(&v))
}

#[pyfunction]
fn authorize(py: Python<'_>, name: &str, implemented: bool) -> PyResult<PyObject> {
    let out = match contract::authorize(name, implemented) {
        Ok(()) => serde_json::json!({"ok": true}),
        Err(msg) => serde_json::json!({"ok": false, "error": msg}),
    };
    to_py(py, &out)
}

#[pyfunction]
fn wrap_result(py: Python<'_>, name: &str, result_json: &str) -> PyResult<PyObject> {
    let v = from_json(result_json)?;
    to_py(py, &contract::wrap_result(name, v))
}

#[pyfunction]
fn wrap_type_error(py: Python<'_>, detail: &str) -> PyResult<PyObject> {
    to_py(py, &contract::wrap_type_error(detail))
}

#[pyfunction]
fn wrap_exception(py: Python<'_>, detail: &str) -> PyResult<PyObject> {
    to_py(py, &contract::wrap_exception(detail))
}

/// bridge_call(name, implemented, exec, result_json, detail) -> dict
/// exec: "ok" / "type" / "exception"
#[pyfunction]
#[pyo3(signature = (name, implemented, exec_kind, result_json = None, detail = ""))]
fn bridge_call(
    py: Python<'_>, name: &str, implemented: bool, exec_kind: &str,
    result_json: Option<&str>, detail: &str,
) -> PyResult<PyObject> {
    let exec_result = match exec_kind {
        "ok" => Ok(result_json.map(from_json).transpose()?.unwrap_or(Value::Null)),
        "type" => Err(("type".to_string(), detail.to_string())),
        "exception" => Err(("exception".to_string(), detail.to_string())),
        other => return Err(pyo3::exceptions::PyValueError::new_err(format!("unknown exec kind: {}", other))),
    };
    to_py(py, &contract::bridge_call(name, implemented, exec_result))
}

#[pymodule]
fn magic_bridge(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(is_allowed, m)?)?;
    m.add_function(wrap_pyfunction!(is_read, m)?)?;
    m.add_function(wrap_pyfunction!(is_write, m)?)?;
    m.add_function(wrap_pyfunction!(all_sorted, m)?)?;
    m.add_function(wrap_pyfunction!(read_sorted, m)?)?;
    m.add_function(wrap_pyfunction!(write_sorted, m)?)?;
    m.add_function(wrap_pyfunction!(sanitize_app_info, m)?)?;
    m.add_function(wrap_pyfunction!(sanitize_settings, m)?)?;
    m.add_function(wrap_pyfunction!(authorize, m)?)?;
    m.add_function(wrap_pyfunction!(wrap_result, m)?)?;
    m.add_function(wrap_pyfunction!(wrap_type_error, m)?)?;
    m.add_function(wrap_pyfunction!(wrap_exception, m)?)?;
    m.add_function(wrap_pyfunction!(bridge_call, m)?)?;
    Ok(())
}
