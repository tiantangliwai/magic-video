//! PyO3 绑定：暴露 magic-service 只读方法给 Python。仅在 --features python 时编译。
//! blacklist state 由调用方（代理层）注入 dict，按 (DB_PATH, write_count) 缓存失效；
//! now 日期由调用方注入冻结值，保证与 Python 统计同一时间边界。
use pyo3::prelude::*;
use pythonize::{depythonize, pythonize};
use serde_json::Value;

use magic_blacklist::State as BlacklistState;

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

fn state_from(v: &Bound<'_, PyAny>) -> PyResult<BlacklistState> {
    let value = as_value(v)?;
    serde_json::from_value(value)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
}

#[pyfunction(name = "get_versions")]
#[pyo3(signature = (db_path, file_id))]
fn get_versions_py(py: Python<'_>, db_path: Option<&str>, file_id: i64) -> PyResult<PyObject> {
    to_py(py, &crate::get_versions(text(db_path), file_id))
}

#[pyfunction(name = "get_stats")]
#[pyo3(signature = (db_path, state))]
fn get_stats_py(py: Python<'_>, db_path: Option<&str>, state: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    to_py(py, &crate::get_stats(text(db_path), &state_from(state)?))
}

#[pyfunction(name = "get_history")]
#[pyo3(signature = (db_path, limit, pref, state))]
fn get_history_py(
    py: Python<'_>,
    db_path: Option<&str>,
    limit: i64,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_history(text(db_path), limit, text(pref), &state_from(state)?))
}

#[pyfunction(name = "get_watch_stats")]
#[pyo3(signature = (db_path, days, pref, state, now))]
fn get_watch_stats_py(
    py: Python<'_>,
    db_path: Option<&str>,
    days: i64,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
    now: Option<&str>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_watch_stats(text(db_path), days, text(pref), &state_from(state)?, text(now)))
}

#[pyfunction(name = "get_watch_calendar")]
#[pyo3(signature = (db_path, month, pref, state, now))]
fn get_watch_calendar_py(
    py: Python<'_>,
    db_path: Option<&str>,
    month: Option<&str>,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
    now: Option<&str>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_watch_calendar(text(db_path), text(month), text(pref), &state_from(state)?, text(now)))
}

#[pyfunction(name = "get_work_meta")]
#[pyo3(signature = (db_path, work_keys))]
fn get_work_meta_py(py: Python<'_>, db_path: Option<&str>, work_keys: &Bound<'_, PyAny>) -> PyResult<PyObject> {
    let keys = as_value(work_keys)?;
    let arr = keys.as_array().cloned().unwrap_or_default();
    to_py(py, &crate::get_work_meta(text(db_path), &arr))
}

#[pyfunction(name = "get_episode_review")]
#[pyo3(signature = (db_path, limit, pref, state))]
fn get_episode_review_py(
    py: Python<'_>,
    db_path: Option<&str>,
    limit: i64,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_episode_review(text(db_path), limit, text(pref), &state_from(state)?))
}

#[pyfunction(name = "get_watched_list")]
#[pyo3(signature = (db_path, limit, keyword, state))]
fn get_watched_list_py(
    py: Python<'_>,
    db_path: Option<&str>,
    limit: i64,
    keyword: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_watched_list(text(db_path), limit, text(keyword), &state_from(state)?))
}

#[pyfunction(name = "get_directories")]
#[pyo3(signature = (db_path))]
fn get_directories_py(py: Python<'_>, db_path: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::get_directories(text(db_path)))
}

#[pyfunction(name = "scrape_cache_stats")]
#[pyo3(signature = (db_path, now))]
fn scrape_cache_stats_py(py: Python<'_>, db_path: Option<&str>, now: Option<&str>) -> PyResult<PyObject> {
    to_py(py, &crate::scrape_cache_stats(text(db_path), text(now)))
}

#[pyfunction(name = "get_media_files")]
#[pyo3(signature = (db_path, keyword, limit, pref, state))]
fn get_media_files_py(
    py: Python<'_>,
    db_path: Option<&str>,
    keyword: Option<&str>,
    limit: i64,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_media_files(text(db_path), text(keyword), limit, text(pref), &state_from(state)?))
}

#[pyfunction(name = "get_completed")]
#[pyo3(signature = (db_path, limit, pref, state))]
fn get_completed_py(
    py: Python<'_>,
    db_path: Option<&str>,
    limit: i64,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_completed(text(db_path), limit, text(pref), &state_from(state)?))
}

#[pyfunction(name = "get_continue_watching_rows")]
#[pyo3(signature = (db_path, size, pref, state))]
fn get_continue_watching_rows_py(
    py: Python<'_>,
    db_path: Option<&str>,
    size: i64,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
) -> PyResult<PyObject> {
    to_py(py, &crate::get_continue_watching_rows(text(db_path), size, text(pref), &state_from(state)?))
}

#[pyfunction(name = "media_files_page_rows")]
#[pyo3(signature = (db_path, options, pref, state, page, size, covered_ids = None))]
fn media_files_page_rows_py(
    py: Python<'_>,
    db_path: Option<&str>,
    options: &Bound<'_, PyAny>,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
    page: i64,
    size: i64,
    covered_ids: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyObject> {
    let options_v = as_value(options)?;
    let covered: Option<Vec<i64>> = match covered_ids {
        Some(v) => {
            let arr = as_value(v)?;
            Some(arr.as_array().cloned().unwrap_or_default()
                .iter().filter_map(|x| x.as_i64()).collect())
        }
        None => None,
    };
    to_py(py, &crate::media_files_page_rows(
        text(db_path), &options_v, text(pref), &state_from(state)?,
        page, size, covered.as_deref(),
    ))
}

#[pyfunction(name = "media_tree_rows")]
#[pyo3(signature = (db_path, options, pref, state, covered_ids = None))]
fn media_tree_rows_py(
    py: Python<'_>,
    db_path: Option<&str>,
    options: &Bound<'_, PyAny>,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
    covered_ids: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyObject> {
    let options_v = as_value(options)?;
    let covered: Option<Vec<i64>> = match covered_ids {
        Some(v) => {
            let arr = as_value(v)?;
            Some(arr.as_array().cloned().unwrap_or_default()
                .iter().filter_map(|x| x.as_i64()).collect())
        }
        None => None,
    };
    to_py(py, &crate::media_tree_rows(
        text(db_path), &options_v, text(pref), &state_from(state)?, covered.as_deref(),
    ))
}

#[pyfunction(name = "media_wall_rows")]
#[pyo3(signature = (db_path, options, pref, state, covered_ids = None))]
fn media_wall_rows_py(
    py: Python<'_>,
    db_path: Option<&str>,
    options: &Bound<'_, PyAny>,
    pref: Option<&str>,
    state: &Bound<'_, PyAny>,
    covered_ids: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyObject> {
    let options_v = as_value(options)?;
    let covered: Option<Vec<i64>> = match covered_ids {
        Some(v) => {
            let arr = as_value(v)?;
            Some(arr.as_array().cloned().unwrap_or_default()
                .iter().filter_map(|x| x.as_i64()).collect())
        }
        None => None,
    };
    to_py(py, &crate::media_wall_rows(
        text(db_path), &options_v, text(pref), &state_from(state)?, covered.as_deref(),
    ))
}

#[pymodule]
fn magic_service(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(get_versions_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_stats_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_history_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_watch_stats_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_watch_calendar_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_work_meta_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_episode_review_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_watched_list_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_directories_py, m)?)?;
    m.add_function(wrap_pyfunction!(scrape_cache_stats_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_media_files_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_completed_py, m)?)?;
    m.add_function(wrap_pyfunction!(get_continue_watching_rows_py, m)?)?;
    m.add_function(wrap_pyfunction!(media_files_page_rows_py, m)?)?;
    m.add_function(wrap_pyfunction!(media_tree_rows_py, m)?)?;
    m.add_function(wrap_pyfunction!(media_wall_rows_py, m)?)?;
    Ok(())
}
