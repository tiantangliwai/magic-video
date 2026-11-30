//! PyO3 绑定：把 magic-text 的纯函数暴露给 Python，替换 app/textmatch.py。
//! 仅在 `--features python` 时编译；默认 cargo test 不依赖 pyo3。
use pyo3::prelude::*;

use crate::{
    clean_title, local_hit, looks_like_release, loose_title_hit, match_score, matches, normalize,
    query_variants, LOOSE_BIGRAM_COVER, LOOSE_MIN_CJK,
};

// Python 版对 None 做 str(text or "") → 空串；PyO3 用 Option<&str> 对齐这个容错。
fn py_text<'a>(v: Option<&'a str>) -> &'a str {
    v.unwrap_or("")
}

#[pyfunction(name = "normalize")]
#[pyo3(signature = (text))]
fn normalize_py(text: Option<&str>) -> String {
    normalize(py_text(text))
}

#[pyfunction(name = "clean_title")]
#[pyo3(signature = (text))]
fn clean_title_py(text: Option<&str>) -> String {
    clean_title(py_text(text))
}

#[pyfunction(name = "looks_like_release")]
#[pyo3(signature = (text))]
fn looks_like_release_py(text: Option<&str>) -> bool {
    looks_like_release(py_text(text))
}

#[pyfunction(name = "query_variants")]
#[pyo3(signature = (title, limit = 6))]
fn query_variants_py(title: Option<&str>, limit: usize) -> Vec<String> {
    query_variants(py_text(title), limit)
}

#[pyfunction(name = "loose_title_hit")]
#[pyo3(signature = (variant, haystack))]
fn loose_title_hit_py(variant: Option<&str>, haystack: Option<&str>) -> bool {
    loose_title_hit(py_text(variant), py_text(haystack))
}

#[pyfunction(name = "match_score")]
#[pyo3(signature = (candidate, want))]
fn match_score_py(candidate: Option<&str>, want: Option<&str>) -> f64 {
    match_score(py_text(candidate), py_text(want))
}

#[pyfunction(name = "matches")]
#[pyo3(signature = (candidate, variants, threshold = 0.55))]
fn matches_py(candidate: Option<&str>, variants: Vec<String>, threshold: f64) -> bool {
    matches(py_text(candidate), &variants, threshold)
}

#[pyfunction(name = "local_hit")]
#[pyo3(signature = (haystack, variants))]
fn local_hit_py(haystack: Option<&str>, variants: Vec<String>) -> bool {
    local_hit(py_text(haystack), &variants)
}

#[pymodule]
fn magic_text(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(normalize_py, m)?)?;
    m.add_function(wrap_pyfunction!(clean_title_py, m)?)?;
    m.add_function(wrap_pyfunction!(looks_like_release_py, m)?)?;
    m.add_function(wrap_pyfunction!(query_variants_py, m)?)?;
    m.add_function(wrap_pyfunction!(loose_title_hit_py, m)?)?;
    m.add_function(wrap_pyfunction!(match_score_py, m)?)?;
    m.add_function(wrap_pyfunction!(matches_py, m)?)?;
    m.add_function(wrap_pyfunction!(local_hit_py, m)?)?;
    m.add("LOOSE_MIN_CJK", LOOSE_MIN_CJK)?;
    m.add("LOOSE_BIGRAM_COVER", LOOSE_BIGRAM_COVER)?;
    Ok(())
}
