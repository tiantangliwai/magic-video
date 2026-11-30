//! magic-blacklist：app/blacklist.py 的 Rust 复刻（逐条对齐 Python 行为）。
//!
//! 纯逻辑模块：不读库、不读配置。词表 / 路径 / 开关由调用方注入（对应 Python 的
//! `_state()` 快照），因此可在隔离环境 100% parity 对拍。
//!
//! 铁律：只影响「展示」过滤，不删行、不改进度 / 会话。

mod variants;

use std::collections::HashSet;
use std::sync::OnceLock;

use magic_core::util::nfkc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(feature = "python")]
pub mod python;

/// 黑名单运行时快照（对应 Python `_state()` 的 keywords/norm/paths/enabled）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct State {
    pub keywords: Vec<String>,
    pub norm: Vec<String>,
    pub paths: Vec<String>,
    pub enabled: bool,
}

impl State {
    pub fn active(&self) -> bool {
        self.enabled && (!self.keywords.is_empty() || !self.paths.is_empty())
    }
}

fn variant_map() -> &'static std::collections::HashMap<char, char> {
    static MAP: OnceLock<std::collections::HashMap<char, char>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = std::collections::HashMap::new();
        for (k, v) in variants::VARIANTS {
            if let (Some(kc), Some(vc)) = (k.chars().next(), v.chars().next()) {
                if k.chars().count() == 1 && v.chars().count() == 1 {
                    m.insert(kc, vc);
                }
            }
        }
        m
    })
}

/// str.translate：分隔符删除，异体字归并，其余原样。输入是单个字符。
fn translate_char(ch: char) -> Option<char> {
    if variants::SEP_CHARS.contains(&ch) {
        return None;
    }
    if let Some(v) = variant_map().get(&ch) {
        return Some(*v);
    }
    Some(ch)
}

/// `normalize_name`：NFKC → lower → translate（去连接符 + 异体字归并）。
pub fn normalize_name(text: &str) -> String {
    let folded = nfkc(text);
    let mut out = String::new();
    for ch in folded.to_lowercase().chars() {
        if let Some(v) = translate_char(ch) {
            out.push(v);
        }
    }
    out
}

/// `normalize_path`：反斜杠转正斜杠、strip、小写、连续斜杠合一、去首尾斜杠。
/// 不做 NFKC / 异体字 / 连接符归并。
pub fn normalize_path(text: &str) -> String {
    let s = text.replace('\\', "/");
    let s = s.trim().to_lowercase();
    let mut s = s;
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    s.trim_matches('/').to_string()
}

/// `_fold`：逐字符折叠并记下每个输出字符来自原文的哪个下标。
/// 返回 (折叠串, 下标表, NFKC 原文)。
pub fn fold(text: &str) -> (String, Vec<usize>, String) {
    let source = nfkc(text);
    let mut chars: Vec<char> = Vec::new();
    let mut index: Vec<usize> = Vec::new();
    for (pos, ch) in source.chars().enumerate() {
        for lc in ch.to_lowercase() {
            if let Some(v) = translate_char(lc) {
                chars.push(v);
                index.push(pos);
            }
        }
    }
    (chars.into_iter().collect(), index, source)
}

fn is_short_ascii(word: &str) -> bool {
    let n = word.chars().count();
    n <= 4 && word.chars().all(|c| c.is_ascii() && c.is_ascii_alphanumeric())
}

fn is_ascii_letter(ch: char) -> bool {
    ch.is_ascii() && ch.is_ascii_alphabetic()
}

/// 在字符切片上找 word 子串，返回字符索引（Python str.find 是字符索引，不是字节）。
fn find_chars(hay: &[char], word: &[char], from: usize) -> Option<usize> {
    if word.is_empty() || from + word.len() > hay.len() {
        return None;
    }
    (from..=hay.len() - word.len()).find(|&i| hay[i..i + word.len()] == *word)
}

/// `_short_word_hit`：短英文词命中位置的左右原始字符都不能是英文字母。
fn short_word_hit(hay: &[char], index: &[usize], source: &[char], word: &[char]) -> bool {
    let mut start = 0usize;
    while let Some(pos) = find_chars(hay, word, start) {
        let head = index[pos];
        let tail = index[pos + word.len() - 1] + 1;
        let left = if head > 0 { source[head - 1] } else { '\0' };
        let right = if tail < source.len() { source[tail] } else { '\0' };
        if !is_ascii_letter(left) && !is_ascii_letter(right) {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// `_match_text`：名称命中判定的唯一实现。
pub fn match_text(text: &str, state: &State) -> bool {
    if !state.active() {
        return false;
    }
    let hay = normalize_name(text);
    if hay.trim().is_empty() {
        return false;
    }
    let kws = &state.norm;
    if !kws.iter().any(|w| hay.contains(w)) {
        return false;
    }
    let matched: Vec<&String> = kws.iter().filter(|w| hay.contains(w.as_str())).collect();
    // 长词 / 中文词直接命中，不必回查边界。
    if matched.iter().any(|w| !is_short_ascii(w)) {
        return true;
    }
    let (folded, index, source_owned) = fold(text);
    let source: Vec<char> = source_owned.chars().collect();
    let hay_chars: Vec<char> = folded.chars().collect();
    matched
        .iter()
        .any(|w| short_word_hit(&hay_chars, &index, &source, &w.chars().collect::<Vec<_>>()))
}

/// `_path_segment_hit`：路径片段必须落在完整路径段上。
fn path_segment_hit(hay: &[char], frag: &[char]) -> bool {
    if frag.is_empty() {
        return false;
    }
    let mut start = 0usize;
    loop {
        let Some(pos) = find_chars(hay, frag, start) else {
            return false;
        };
        let left_ok = pos == 0 || hay[pos - 1] == '/';
        let end = pos + frag.len();
        let right_ok = end == hay.len() || hay[end] == '/';
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
}

/// `path_hit`：路径包含任一屏蔽片段（按完整路径段边界）即命中。
pub fn path_hit(path: &str, state: &State) -> bool {
    if !state.active() {
        return false;
    }
    let hay = normalize_path(path);
    if hay.is_empty() {
        return false;
    }
    let hay_chars: Vec<char> = hay.chars().collect();
    state
        .paths
        .iter()
        .any(|frag| path_segment_hit(&hay_chars, &frag.chars().collect::<Vec<_>>()))
}

/// `hit(*names)`：任一名称包含任一关键词即命中。
pub fn hit(names: &[&str], state: &State) -> bool {
    match_text(&names.join("\n"), state)
}

/// Python `str(value or "")` 的 JSON 版：None/false/0/空串 → 空串。
fn py_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::Bool(b)) => if *b { "True".to_string() } else { String::new() },
        Some(Value::Number(n)) => {
            if n.as_i64() == Some(0) || n.as_f64() == Some(0.0) {
                String::new()
            } else {
                n.to_string()
            }
        }
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Python `_ROW_KEYS` 默认值。
pub fn filter_default_keys() -> Vec<String> {
    ["filename", "title_guess", "title_cn", "display_title", "title", "raw_text"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// `filter_rows`：给查出来的行做 Python 侧过滤（只隐藏，不修改行内容）。
pub fn filter_rows(rows: &[Value], keys: &[String], state: &State) -> Vec<Value> {
    if !state.active() {
        return rows.to_vec();
    }
    let paths_on = !state.paths.is_empty();
    let mut out = Vec::new();
    for r in rows {
        let parts: Vec<String> = keys
            .iter()
            .filter(|k| r.get(k.as_str()).is_some())
            .map(|k| py_str(r.get(k.as_str())))
            .collect();
        if match_text(&parts.join("\n"), state) {
            continue;
        }
        if paths_on && path_hit(&py_str(r.get("path")), state) {
            continue;
        }
        out.push(r.clone());
    }
    out
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn sql_expressions(alias: &str) -> [String; 3] {
    [
        format!("lower({}.filename)", alias),
        format!("lower(COALESCE({}.title_guess, ''))", alias),
        format!("lower(COALESCE({}.title_cn, ''))", alias),
    ]
}

/// `sql_clause`：SQL 粗筛片段 + 参数。开关关闭 / 词表为空返回 ("", [])。
pub fn sql_clause(alias: &str, state: &State) -> (String, Vec<String>) {
    if !state.active() {
        return (String::new(), Vec::new());
    }
    let fields = sql_expressions(alias);
    let mut parts: Vec<String> = Vec::new();
    let mut params: Vec<String> = Vec::new();
    for kw in &state.keywords {
        if is_short_ascii(kw) {
            for expr in &fields {
                parts.push(format!(
                    "({e} GLOB ? AND {e} NOT GLOB ? AND {e} NOT GLOB ?)",
                    e = expr
                ));
                params.push(format!("*{}*", kw));
                params.push(format!("*[a-z]{}*", kw));
                params.push(format!("*{}[a-z]*", kw));
            }
            continue;
        }
        let like = format!("%{}%", escape_like(kw));
        let ors = fields
            .iter()
            .map(|e| format!("{} LIKE ? ESCAPE '\\'", e))
            .collect::<Vec<_>>()
            .join(" OR ");
        parts.push(format!("({})", ors));
        for _ in &fields {
            params.push(like.clone());
        }
    }
    if !state.paths.is_empty() {
        let path_expr = format!("replace(lower({}.path), char(92), '/')", alias);
        let wrapped = format!("('/' || {} || '/')", path_expr);
        for frag in &state.paths {
            parts.push(format!("({} LIKE ? ESCAPE '\\')", wrapped));
            // Python: f"%/{_escape_like(frag)}/%" —— 首尾都要有 /
            params.push(format!("%/{}/%", escape_like(frag)));
        }
    }
    if parts.is_empty() {
        (String::new(), Vec::new())
    } else {
        (format!("NOT ({})", parts.join(" OR ")), params)
    }
}

/// 从原始设置串构建 State（对应 Python `_state()` 的词表构建部分）。
/// 分隔符：`[,，、;；|\r\n]+`。
pub fn build_state(raw_words: &str, raw_paths: &str, enabled_flag: &str) -> State {
    fn split_parts(s: &str) -> impl Iterator<Item = &str> {
        s.split(|c: char| matches!(c, ',' | '，' | '、' | ';' | '；' | '|' | '\r' | '\n'))
    }

    let mut keywords: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for part in split_parts(raw_words) {
        let word = part.trim().to_lowercase();
        if word.is_empty() {
            continue;
        }
        let key = normalize_name(&word);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        keywords.push(word);
    }

    let mut paths: Vec<String> = Vec::new();
    let mut seen_path: HashSet<String> = HashSet::new();
    for part in split_parts(raw_paths) {
        let key = normalize_path(part);
        if key.is_empty() || !seen_path.insert(key.clone()) {
            continue;
        }
        paths.push(key);
    }

    let flag = enabled_flag.trim().to_lowercase();
    let enabled = !matches!(flag.as_str(), "0" | "false" | "off" | "no" | "");

    let norm = keywords.iter().map(|w| normalize_name(w)).collect();
    State { keywords, norm, paths, enabled }
}

/// `status()`：只读快照。
pub fn status(state: &State) -> Value {
    serde_json::json!({
        "enabled": state.enabled,
        "count": state.keywords.len(),
        "keywords": state.keywords,
        "paths": state.paths,
        "path_count": state.paths.len(),
    })
}
