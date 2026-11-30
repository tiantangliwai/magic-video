//! PyO3 绑定：暴露 magic-core 纯函数给 Python。仅在 --features python 时编译。
//! 用 pythonize 把 serde 结构自动转 dict/list；默认参数对齐 Python 侧。
use pyo3::prelude::*;
use pythonize::pythonize;

use crate::{
    clean_line, clean_watched_title, episode_from_filename, make_record, normalize_title,
    parse_filename, parse_line, parse_text, season_key, season_tokens, sync_key,
    work_title_from_filename,
};

fn text<'a>(v: Option<&'a str>) -> &'a str { v.unwrap_or("") }

/// pythonize 返回 (Bound<PyAny>, PythonizeError)，统一转成 PyO3 的 PyObject。
fn to_py<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<PyObject> {
    pythonize(py, value)
        .map(|b| b.unbind())
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[pyfunction(name = "parse_filename")]
#[pyo3(signature = (filename))]
fn parse_filename_py(py: Python<'_>, filename: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &parse_filename(text(filename)))
}

#[pyfunction(name = "normalize_title")]
#[pyo3(signature = (title))]
fn normalize_title_py(title: Option<&str>) -> String {
    normalize_title(title)
}

#[pyfunction(name = "clean_line")]
#[pyo3(signature = (raw))]
fn clean_line_py(raw: Option<&str>) -> String {
    clean_line(raw)
}

#[pyfunction(name = "clean_watched_title")]
#[pyo3(signature = (title))]
fn clean_watched_title_py(title: Option<&str>) -> String {
    clean_watched_title(title)
}

#[pyfunction(name = "season_tokens")]
#[pyo3(signature = (text))]
fn season_tokens_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    let (seasons, rest) = season_tokens(text(text_arg));
    to_py(py, &serde_json::json!({"seasons": seasons, "rest": rest}))
}

#[pyfunction(name = "season_key")]
#[pyo3(signature = (value))]
fn season_key_py(value: Option<&str>) -> i64 {
    season_key(value)
}

#[pyfunction(name = "sync_key")]
#[pyo3(signature = (title, season))]
fn sync_key_py(title: Option<&str>, season: Option<&str>) -> String {
    sync_key(title, season)
}

#[pyfunction(name = "work_title_from_filename")]
#[pyo3(signature = (title, episode_no = None))]
fn work_title_py(title: Option<&str>, episode_no: Option<i64>) -> String {
    work_title_from_filename(title, episode_no)
}

#[pyfunction(name = "episode_from_filename")]
#[pyo3(signature = (title, episode_no = None))]
fn episode_from_filename_py(title: Option<&str>, episode_no: Option<i64>) -> Option<i64> {
    episode_from_filename(title, episode_no)
}

#[pyfunction(name = "parse_line")]
#[pyo3(signature = (line))]
fn parse_line_py(py: Python<'_>, line: Option<&str>) -> PyResult<PyObject> {
    match parse_line(line) {
        Some(r) => to_py(py, &r),
        None => Ok(py.None()),
    }
}

#[pyfunction(name = "parse_text")]
#[pyo3(signature = (text))]
fn parse_text_py(py: Python<'_>, text_arg: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &parse_text(text_arg))
}

#[pyfunction(name = "make_record")]
#[pyo3(signature = (raw, title, season = None, ep_from = None, ep_to = None))]
fn make_record_py(
    py: Python<'_>, raw: Option<&str>, title: Option<&str>, season: Option<i64>,
    ep_from: Option<i64>, ep_to: Option<i64>,
) -> PyResult<PyObject> {
    to_py(py, &make_record(text(raw), text(title), season, ep_from, ep_to))
}

#[pyfunction(name = "under_prefix")]
#[pyo3(signature = (path, prefix))]
fn under_prefix_py(path: Option<&str>, prefix: Option<&str>) -> bool {
    crate::under_prefix(text(path), text(prefix))
}

#[pymodule]
fn magic_core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(under_prefix_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_filename_py, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_title_py, m)?)?;
    m.add_function(wrap_pyfunction!(clean_line_py, m)?)?;
    m.add_function(wrap_pyfunction!(clean_watched_title_py, m)?)?;
    m.add_function(wrap_pyfunction!(season_tokens_py, m)?)?;
    m.add_function(wrap_pyfunction!(season_key_py, m)?)?;
    m.add_function(wrap_pyfunction!(sync_key_py, m)?)?;
    m.add_function(wrap_pyfunction!(work_title_py, m)?)?;
    m.add_function(wrap_pyfunction!(episode_from_filename_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_line_py, m)?)?;
    m.add_function(wrap_pyfunction!(parse_text_py, m)?)?;
    m.add_function(wrap_pyfunction!(make_record_py, m)?)?;
    Ok(())
}
