//! PyO3 绑定：暴露 magic-io 纯解析函数给 Python。仅在 --features python 时编译。
use pyo3::prelude::*;
use pythonize::{depythonize, pythonize};
use serde_json::Value;

fn text<'a>(v: Option<&'a str>) -> &'a str {
    v.unwrap_or("")
}

fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn as_value(v: &Bound<'_, PyAny>) -> PyResult<Value> {
    depythonize(v).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[pyfunction(name = "detect_format")]
#[pyo3(signature = (filename, text_arg))]
fn detect_format_py(filename: Option<&str>, text_arg: Option<&str>) -> String {
    crate::detect_format(text(filename), text(text_arg))
}

#[pyfunction(name = "to_int")]
fn to_int_py(value: &Bound<'_, PyAny>) -> i64 {
    let v = as_value(value).unwrap_or(Value::Null);
    crate::to_int(Some(&v))
}

#[pyfunction(name = "parse_mal_xml")]
#[pyo3(signature = (text_arg))]
fn parse_mal_xml_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::parse_mal_xml(text(text_arg)))
}

#[pyfunction(name = "parse_bangumi_json")]
#[pyo3(signature = (text_arg))]
fn parse_bangumi_json_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::parse_bangumi_json(text(text_arg)))
}

#[pyfunction(name = "parse_any")]
#[pyo3(signature = (filename, text_arg))]
fn parse_any_py(py: Python<'_>, filename: Option<&str>, text_arg: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::parse_any(text(filename), text(text_arg)))
}

#[pyfunction(name = "load_json_items")]
#[pyo3(signature = (text_arg))]
fn load_json_items_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::load_json_items_json(text(text_arg)))
}

#[pyfunction(name = "normalize_rows")]
#[pyo3(signature = (raw, columns))]
fn normalize_rows_py(
    py: Python<'_>,
    raw: &Bound<'_, PyAny>,
    columns: Vec<String>,
) -> PyResult<PyObject> {
    let raw_value = as_value(raw)?;
    let (used, values) = crate::normalize_rows(Some(&raw_value), &columns);
    to_py(py, &serde_json::json!({"used": used, "values": values}))
}

#[pyfunction(name = "safe_folder")]
#[pyo3(signature = (title))]
fn safe_folder_py(title: Option<&str>) -> String {
    crate::safe_folder(text(title))
}

#[pymodule]
fn magic_io(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(detect_format_py, m)?)?;
    m.add_function(wrap_pyfunction!(to_int_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_mal_xml_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_bangumi_json_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_any_py, m)?)?;
    m.add_function(wrap_pyfunction!(load_json_items_py, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_rows_py, m)?)?;
    m.add_function(wrap_pyfunction!(safe_folder_py, m)?)?;
    Ok(())
}
