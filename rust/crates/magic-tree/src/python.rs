//! PyO3 绑定：把 library_tree.build_tree 暴露给 Python。仅在 --features python 时编译。
//! 输入/输出都走 pythonize，保持 Python dict/list 结构；py_str 对齐 Python `str(x or "")`。
use pyo3::prelude::*;
use pythonize::{depythonize, pythonize};
use serde_json::Value;
use std::collections::HashMap;

use crate::{py_str, Directory, Row};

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

#[pyfunction(name = "build_tree")]
#[pyo3(signature = (rows, mode = "series", directories = None, labels = None))]
fn build_tree_py(
    py: Python<'_>,
    rows: &Bound<'_, PyAny>,
    mode: Option<&str>,
    directories: Option<&Bound<'_, PyAny>>,
    labels: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyObject> {
    let rows_json: Vec<Value> = depy(rows)?;
    let rows: Vec<Row> = rows_json.iter().map(Row::from_json).collect();

    let dirs: Vec<Directory> = match directories {
        Some(obj) => depy::<Vec<Value>>(obj)?
            .iter()
            .map(Directory::from_json)
            .collect(),
        None => Vec::new(),
    };

    let labels: HashMap<String, String> = match labels {
        Some(obj) => depy::<HashMap<String, Value>>(obj)?
            .into_iter()
            .map(|(k, v)| (k, py_str(&v).trim().to_string()))
            .collect(),
        None => HashMap::new(),
    };

    let result = crate::build_tree(&rows, mode.unwrap_or("series"), &dirs, &labels);
    to_py(py, &result)
}

#[pymodule]
fn magic_tree(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(build_tree_py, m)?)?;
    Ok(())
}
