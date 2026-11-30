//! PyO3 绑定：暴露 magic-blacklist 纯函数给 Python。仅在 --features python 时编译。
use pyo3::prelude::*;
use pythonize::{depythonize, pythonize};
use serde_json::Value;

use crate::State;

fn text<'a>(v: Option<&'a str>) -> &'a str {
    v.unwrap_or("")
}

fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn state_from_py(v: &Bound<'_, PyAny>) -> PyResult<State> {
    let value: Value = depythonize(v)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    serde_json::from_value(value)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[pyfunction(name = "normalize_name")]
#[pyo3(signature = (text_arg))]
fn normalize_name_py(text_arg: Option<&str>) -> String {
    crate::normalize_name(text(text_arg))
}

#[pyfunction(name = "normalize_path")]
#[pyo3(signature = (text_arg))]
fn normalize_path_py(text_arg: Option<&str>) -> String {
    crate::normalize_path(text(text_arg))
}

#[pyfunction(name = "build_state")]
#[pyo3(signature = (raw_words, raw_paths, enabled_flag))]
fn build_state_py(
    py: Python<'_>,
    raw_words: Option<&str>,
    raw_paths: Option<&str>,
    enabled_flag: Option<&str>,
) -> PyResult<PyObject> {
    to_py(
        py,
        &crate::build_state(text(raw_words), text(raw_paths), text(enabled_flag)),
    )
}

#[pyfunction(name = "active")]
fn active_py(state: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(state_from_py(state)?.active())
}

#[pyfunction(name = "match_text")]
#[pyo3(signature = (text_arg, state))]
fn match_text_py(
    text_arg: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    Ok(crate::match_text(text(text_arg), &state_from_py(state)?))
}

#[pyfunction(name = "hit")]
fn hit_py(names: Vec<String>, state: &Bound<'_, PyAny>) -> PyResult<bool> {
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    Ok(crate::hit(&refs, &state_from_py(state)?))
}

#[pyfunction(name = "path_hit")]
#[pyo3(signature = (path, state))]
fn path_hit_py(path: Option<&str>, state: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(crate::path_hit(text(path), &state_from_py(state)?))
}

#[pyfunction(name = "filter_rows")]
#[pyo3(signature = (rows, keys, state))]
fn filter_rows_py(
    py: Python<'_>,
    rows: &Bound<'_, PyAny>,
    keys: Vec<String>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let rows_value: Value = depythonize(rows)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let arr = rows_value.as_array().cloned().unwrap_or_default();
    let out = crate::filter_rows(&arr, &keys, &state_from_py(state)?);
    to_py(py, &out)
}

#[pyfunction(name = "sql_clause")]
#[pyo3(signature = (alias, state))]
fn sql_clause_py(
    alias: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<(String, Vec<String>)> {
    Ok(crate::sql_clause(text(alias), &state_from_py(state)?))
}

#[pyfunction(name = "status")]
fn status_py(py: Python<'_>, state: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    to_py(py, &crate::status(&state_from_py(state)?))
}

#[pymodule]
fn magic_blacklist(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(normalize_name_py, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_path_py, m)?)?;
    m.add_function(wrap_pyfunction!(build_state_py, m)?)?;
    m.add_function(wrap_pyfunction!(active_py, m)?)?;
    m.add_function(wrap_pyfunction!(match_text_py, m)?)?;
    m.add_function(wrap_pyfunction!(hit_py, m)?)?;
    m.add_function(wrap_pyfunction!(path_hit_py, m)?)?;
    m.add_function(wrap_pyfunction!(filter_rows_py, m)?)?;
    m.add_function(wrap_pyfunction!(sql_clause_py, m)?)?;
    m.add_function(wrap_pyfunction!(status_py, m)?)?;
    Ok(())
}
