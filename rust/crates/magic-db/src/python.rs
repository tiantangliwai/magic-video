//! PyO3 绑定：暴露 magic-db 底座原语。仅在 --features python 时编译。
use pyo3::prelude::*;
use pythonize::{depythonize, pythonize};
use serde_json::Value;
use std::collections::HashMap;

fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn depy<T>(obj: &Bound<'_, PyAny>) -> PyResult<T>
where
    T: for<'de> serde::Deserialize<'de>,
{
    depythonize(obj).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn py_str(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    obj.str()?.extract()
}

fn defaults_strings(obj: &Bound<'_, PyAny>) -> PyResult<HashMap<String, String>> {
    let raw: HashMap<String, Value> = depy(obj)?;
    Ok(raw
        .into_iter()
        .map(|(k, v)| {
            let s = match v {
                Value::Null => "None".to_string(),
                Value::Bool(b) => if b { "True".to_string() } else { "False".to_string() },
                Value::Number(n) => n.to_string(),
                Value::String(s) => s,
                other => other.to_string(),
            };
            (k, s)
        })
        .collect())
}

fn mapped<F, T>(_py: Python<'_>, result: Result<T, String>, convert: F) -> PyResult<PyObject>
where
    F: FnOnce(T) -> PyObject,
{
    match result {
        Ok(value) => Ok(convert(value)),
        Err(err) => Err(pyo3::exceptions::PyValueError::new_err(err)),
    }
}

#[pyfunction(name = "now")]
fn now_py() -> String { crate::now() }

#[pyfunction(name = "write_count")]
fn write_count_py() -> usize { crate::write_count() }

#[pyfunction(name = "is_busy")]
#[pyo3(signature = (message))]
fn is_busy_py(message: Option<&str>) -> bool {
    crate::is_busy_message(message.unwrap_or(""))
}

#[pyfunction(name = "init_db")]
#[pyo3(signature = (path, defaults))]
fn init_db_py(path: Option<&str>, defaults: &Bound<'_, PyAny>) -> PyResult<()> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    crate::init_db(path, &defaults_strings(defaults)?)
        .map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction(name = "rows")]
#[pyo3(signature = (path, sql, params = None))]
fn rows_py(py: Python<'_>, path: Option<&str>, sql: Option<&str>, params: Option<&Bound<'_, PyAny>>) -> PyResult<PyObject> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let sql = sql.unwrap_or("");
    let params: Vec<Value> = match params { Some(obj) => depy(obj)?, None => Vec::new() };
    let result = crate::rows(path, sql, &params);
    mapped(py, result, |v| pythonize(py, &v).map(|b| b.unbind()).unwrap())
}

#[pyfunction(name = "row")]
#[pyo3(signature = (path, sql, params = None))]
fn row_py(py: Python<'_>, path: Option<&str>, sql: Option<&str>, params: Option<&Bound<'_, PyAny>>) -> PyResult<PyObject> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let sql = sql.unwrap_or("");
    let params: Vec<Value> = match params { Some(obj) => depy(obj)?, None => Vec::new() };
    let result = crate::row(path, sql, &params);
    mapped(py, result, |v| pythonize(py, &v).map(|b| b.unbind()).unwrap())
}

#[pyfunction(name = "scalar")]
#[pyo3(signature = (path, sql, params = None))]
fn scalar_py(py: Python<'_>, path: Option<&str>, sql: Option<&str>, params: Option<&Bound<'_, PyAny>>) -> PyResult<PyObject> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let sql = sql.unwrap_or("");
    let params: Vec<Value> = match params { Some(obj) => depy(obj)?, None => Vec::new() };
    let result = crate::scalar(path, sql, &params);
    mapped(py, result, |v| pythonize(py, &v).map(|b| b.unbind()).unwrap())
}

#[pyfunction(name = "execute")]
#[pyo3(signature = (path, sql, params = None))]
fn execute_py(path: Option<&str>, sql: Option<&str>, params: Option<&Bound<'_, PyAny>>) -> PyResult<i64> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let sql = sql.unwrap_or("");
    let params: Vec<Value> = match params { Some(obj) => depy(obj)?, None => Vec::new() };
    crate::execute(path, sql, &params).map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction(name = "executemany")]
#[pyo3(signature = (path, sql, payload))]
fn executemany_py(path: Option<&str>, sql: Option<&str>, payload: &Bound<'_, PyAny>) -> PyResult<i64> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let sql = sql.unwrap_or("");
    let payload: Vec<Vec<Value>> = depy(payload)?;
    crate::executemany(path, sql, &payload).map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction(name = "get_setting")]
#[pyo3(signature = (path, key, default = None, defaults = None))]
fn get_setting_py(
    py: Python<'_>,
    path: Option<&str>,
    key: Option<&str>,
    default: Option<&Bound<'_, PyAny>>,
    defaults: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyObject> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let key = key.unwrap_or("");
    let default_value: Option<Value> = match default { Some(obj) => Some(depy(obj)?), None => None };
    let defaults_map = match defaults {
        Some(obj) => defaults_strings(obj)?,
        None => HashMap::new(),
    };
    let result = crate::get_setting(path, key, default_value.as_ref(), &defaults_map);
    mapped(py, result, |v| to_py(py, &v).unwrap())
}

#[pyfunction(name = "get_int")]
#[pyo3(signature = (path, key, default = 0, defaults = None))]
fn get_int_py(
    path: Option<&str>,
    key: Option<&str>,
    default: Option<i64>,
    defaults: Option<&Bound<'_, PyAny>>,
) -> PyResult<i64> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let key = key.unwrap_or("");
    let defaults_map = match defaults {
        Some(obj) => defaults_strings(obj)?,
        None => HashMap::new(),
    };
    crate::get_int(path, key, default.unwrap_or(0), &defaults_map)
        .map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction(name = "set_setting")]
#[pyo3(signature = (path, key, value))]
fn set_setting_py(path: Option<&str>, key: Option<&str>, value: &Bound<'_, PyAny>) -> PyResult<()> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let key = key.unwrap_or("");
    crate::set_setting(path, key, &py_str(value)?)
        .map_err(pyo3::exceptions::PyValueError::new_err)
}

#[pyfunction(name = "all_settings")]
#[pyo3(signature = (path, defaults = None))]
fn all_settings_py(
    py: Python<'_>,
    path: Option<&str>,
    defaults: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyObject> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    let defaults_map: HashMap<String, Value> = match defaults { Some(obj) => depy(obj)?, None => HashMap::new() };
    let result = crate::all_settings(path, &defaults_map);
    mapped(py, result, |v| pythonize(py, &v).map(|b| b.unbind()).unwrap())
}

#[pyfunction(name = "checkpoint")]
#[pyo3(signature = (path, mode = "TRUNCATE"))]
fn checkpoint_py(path: Option<&str>, mode: Option<&str>) -> PyResult<()> {
    let path = path.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("path is required"))?;
    crate::checkpoint(path, mode.unwrap_or("TRUNCATE"));
    Ok(())
}

#[pymodule]
fn magic_db(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(now_py, m)?)?;
    m.add_function(wrap_pyfunction!(write_count_py, m)?)?;
    m.add_function(wrap_pyfunction!(is_busy_py, m)?)?;
    m.add_function(wrap_pyfunction!(init_db_py, m)?)?;
    m.add_function(wrap_pyfunction!(rows_py, m)?)?;
    m.add_function(wrap_pyfunction!(row_py, m)?)?;
    m.add_function(wrap_pyfunction!(scalar_py, m)?)?;
    m.add_function(wrap_pyfunction!(execute_py, m)?)?;
    m.add_function(wrap_pyfunction!(executemany_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_setting_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_int_py, m)?)?;
    m.add_function(wrap_pyfunction!(set_setting_py, m)?)?;
    m.add_function(wrap_pyfunction!(all_settings_py, m)?)?;
    m.add_function(wrap_pyfunction!(checkpoint_py, m)?)?;
    Ok(())
}
