//! PyO3 绑定：暴露 magic-watchlist 给 Python。仅在 --features python 时编译。
use pyo3::prelude::*;
use pythonize::{depythonize, pythonize};
use serde_json::Value;
use std::collections::HashMap;

use crate::MediaRow;

fn text<'a>(v: Option<&'a str>) -> &'a str {
    v.unwrap_or("")
}

fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

fn val_to_py(py: Python<'_>, v: &Value) -> PyResult<PyObject> {
    to_py(py, v)
}

fn defaults_from_py(v: &Bound<'_, PyAny>) -> PyResult<HashMap<String, String>> {
    let value: Value = depythonize(v)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let mut out = HashMap::new();
    if let Value::Object(map) = value {
        for (k, val) in map {
            out.insert(k, match val {
                Value::String(s) => s,
                other => other.to_string(),
            });
        }
    }
    Ok(out)
}

fn media_from_py(v: &Bound<'_, PyAny>) -> PyResult<Vec<MediaRow>> {
    let value: Value = depythonize(v)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let arr = value.as_array().cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .map(|x| {
            let mut m = x.as_object().cloned().unwrap_or_default();
            for key in ["filename", "path", "title_raw", "title_guess", "title_cn", "display_title", "title_hay", "full_hay"] {
                if m.get(key).map_or(false, |v| v.is_null()) {
                    m.insert(key.to_string(), Value::String(String::new()));
                }
            }
            serde_json::from_value(Value::Object(m)).unwrap_or_else(|_| MediaRow {
                id: Value::Null, filename: String::new(), path: String::new(),
                title_raw: String::new(), title_guess: String::new(), title_cn: String::new(),
                season_no: Value::Null, episode_no: Value::Null, display_title: String::new(),
                completed: Value::Null, title_hay: String::new(), full_hay: String::new(),
                tokens: Vec::new(),
            })
        })
        .collect())
}

fn mapped(py: Python<'_>, result: Result<Value, String>) -> PyResult<PyObject> {
    match result {
        Ok(v) => val_to_py(py, &v),
        Err(e) => Err(pyo3::exceptions::PyValueError::new_err(e)),
    }
}

#[pyfunction(name = "clean_line")]
#[pyo3(signature = (line))]
fn clean_line_py(line: Option<&str>) -> String {
    crate::clean_line(text(line))
}

#[pyfunction(name = "parse_sections")]
#[pyo3(signature = (text_arg))]
fn parse_sections_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::parse_sections(text(text_arg)))
}

#[pyfunction(name = "preview")]
#[pyo3(signature = (text_arg))]
fn preview_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    val_to_py(py, &crate::preview(text(text_arg)))
}

#[pyfunction(name = "match_files")]
#[pyo3(signature = (title, media))]
fn match_files_py(py: Python<'_>, title: Option<&str>, media: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    let rows = media_from_py(media)?;
    let m = crate::match_files(text(title), &rows);
    to_py(py, &serde_json::json!({
        "count": m.count, "shown": m.shown, "keyword": m.keyword,
    }))
}

#[pyfunction(name = "import_text")]
#[pyo3(signature = (db_path, text_arg, replace, defaults))]
fn import_text_py(
    py: Python<'_>, db_path: Option<&str>, text_arg: Option<&str>, replace: bool,
    defaults: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    mapped(py, crate::import_text(text(db_path), text(text_arg), replace, &defaults_from_py(defaults)?))
}

#[pyfunction(name = "add")]
#[pyo3(signature = (db_path, title, downloaded, defaults))]
fn add_py(
    py: Python<'_>, db_path: Option<&str>, title: Option<&str>, downloaded: &Bound<'_, PyAny>,
    defaults: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let dl: Value = depythonize(downloaded)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    mapped(py, crate::add(text(db_path), text(title), &dl, &defaults_from_py(defaults)?))
}

#[pyfunction(name = "set_downloaded")]
#[pyo3(signature = (db_path, item_id, downloaded))]
fn set_downloaded_py(
    py: Python<'_>, db_path: Option<&str>, item_id: &Bound<'_, PyAny>, downloaded: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let id: Value = depythonize(item_id)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let dl: Value = depythonize(downloaded)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    mapped(py, crate::set_downloaded(text(db_path), &id, &dl))
}

#[pyfunction(name = "rename")]
#[pyo3(signature = (db_path, item_id, title))]
fn rename_py(
    py: Python<'_>, db_path: Option<&str>, item_id: &Bound<'_, PyAny>, title: Option<&str>,
) -> PyResult<PyObject> {
    let id: Value = depythonize(item_id)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    mapped(py, crate::rename(text(db_path), &id, text(title)))
}

#[pyfunction(name = "remove")]
#[pyo3(signature = (db_path, item_id))]
fn remove_py(py: Python<'_>, db_path: Option<&str>, item_id: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    let id: Value = depythonize(item_id)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    mapped(py, crate::remove(text(db_path), &id))
}

#[pyfunction(name = "move")]
#[pyo3(signature = (db_path, item_id, delta))]
fn move_py(
    py: Python<'_>, db_path: Option<&str>, item_id: &Bound<'_, PyAny>, delta: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let id: Value = depythonize(item_id)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let d: Value = depythonize(delta)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    mapped(py, crate::move_item(text(db_path), &id, &d))
}

#[pyfunction(name = "move_top")]
#[pyo3(signature = (db_path, item_id))]
fn move_top_py(py: Python<'_>, db_path: Option<&str>, item_id: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    let id: Value = depythonize(item_id)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    mapped(py, crate::move_top(text(db_path), &id))
}

#[pyfunction(name = "media_haystacks")]
#[pyo3(signature = (db_path, state, defaults))]
fn media_haystacks_py(
    py: Python<'_>, db_path: Option<&str>, state: &Bound<'_, PyAny>, defaults: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let st_value: Value = depythonize(state)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let st: magic_blacklist::State = serde_json::from_value(st_value)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    let result = crate::media_haystacks(text(db_path), &st, &defaults_from_py(defaults)?);
    match result {
        Ok(rows) => to_py(py, &rows),
        Err(e) => Err(pyo3::exceptions::PyValueError::new_err(e)),
    }
}

#[pyfunction(name = "items")]
#[pyo3(signature = (db_path, keyword, media, defaults))]
fn items_py(
    py: Python<'_>, db_path: Option<&str>, keyword: Option<&str>, media: &Bound<'_, PyAny>,
    defaults: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    let rows = media_from_py(media)?;
    mapped(py, crate::items(text(db_path), text(keyword), &rows, &defaults_from_py(defaults)?))
}

#[pymodule]
fn magic_watchlist(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(clean_line_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_sections_py, m)?)?;
    m.add_function(wrap_pyfunction!(preview_py, m)?)?;
    m.add_function(wrap_pyfunction!(match_files_py, m)?)?;
    m.add_function(wrap_pyfunction!(import_text_py, m)?)?;
    m.add_function(wrap_pyfunction!(add_py, m)?)?;
    m.add_function(wrap_pyfunction!(set_downloaded_py, m)?)?;
    m.add_function(wrap_pyfunction!(rename_py, m)?)?;
    m.add_function(wrap_pyfunction!(remove_py, m)?)?;
    m.add_function(wrap_pyfunction!(move_py, m)?)?;
    m.add_function(wrap_pyfunction!(move_top_py, m)?)?;
    m.add_function(wrap_pyfunction!(media_haystacks_py, m)?)?;
    m.add_function(wrap_pyfunction!(items_py, m)?)?;
    Ok(())
}
