//! library_tree 的数据结构：输入行与输出树节点。
//! 输入行字段一律用 serde_json::Value 承接，保留 Python dict 里的 null / 数字 / 字符串原样，
//! 只在树构建需要字符串时再按 Python 的 `str(x or "")` 语义取值。
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// Python `not value` 在 JSON 值上的等价实现。
pub fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `str(value or "")` 的最小可用等价实现。
pub fn py_str(v: &Value) -> String {
    if !py_truthy(v) {
        return String::new();
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "True".to_string() } else { "False".to_string() },
        _ => v.to_string(),
    }
}

/// Python `value or ""` 的等价实现：保留原类型，只把 falsey 值换成空字符串。
pub fn py_or_empty(v: &Value) -> Value {
    if py_truthy(v) { v.clone() } else { Value::String(String::new()) }
}

/// Python `value or 0` 的等价实现：保留原类型，只把 falsey 值换成 0。
pub fn py_or_zero(v: &Value) -> Value {
    if py_truthy(v) { v.clone() } else { Value::Number(0.into()) }
}

/// 输入行（media_files 一行）。字段与 SQL 查询对齐；缺失字段用 serde default。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Row {
    #[serde(default)] pub id: Value,
    #[serde(default)] pub dir_id: Value,
    #[serde(default)] pub path: Value,
    #[serde(default)] pub filename: Value,
    #[serde(default)] pub size: Value,
    #[serde(default)] pub title_raw: Value,
    #[serde(default)] pub title_guess: Value,
    #[serde(default)] pub title_cn: Value,
    #[serde(default)] pub match_by: Value,
    #[serde(default)] pub season_no: Value,
    #[serde(default)] pub episode_no: Value,
    #[serde(default)] pub year: Value,
    #[serde(default)] pub status: Value,
    #[serde(default)] pub deleted_at: Value,
    #[serde(default)] pub display_title: Value,
    #[serde(default)] pub position_ms: Value,
    #[serde(default)] pub percent: Value,
    #[serde(default)] pub completed: Value,
    #[serde(default)] pub last_played_at: Value,
    // _enrich 注入
    #[serde(default)] pub tree_season: Option<i64>,
    #[serde(default)] pub tree_episode: Option<i64>,
    // _collapse_versions 注入
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub versions: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub version_count: Option<usize>,
    // 生产 SQL 行可能带更多展示字段；Python dict 原样透传，这里也原样保留。
    #[serde(default, flatten)] pub extra: HashMap<String, Value>,
}

impl Row {
    pub fn from_json(v: &Value) -> Self {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }

    pub fn path_str(&self) -> String { py_str(&self.path) }
    pub fn filename_str(&self) -> String { py_str(&self.filename) }
    pub fn title_raw_str(&self) -> String { py_str(&self.title_raw) }
    pub fn title_guess_str(&self) -> String { py_str(&self.title_guess) }
    pub fn title_cn_str(&self) -> String { py_str(&self.title_cn) }
    pub fn match_by_str(&self) -> String { py_str(&self.match_by) }
    pub fn status_str(&self) -> String { py_str(&self.status) }
    pub fn display_title_str(&self) -> String { py_str(&self.display_title) }
    pub fn last_played_at_str(&self) -> String { py_str(&self.last_played_at) }
}

/// 输出树节点（对应 Python _node + _finalize 后的结构）。
#[derive(Debug, Clone, Serialize)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub sub: String,
    pub file_count: usize,
    pub watched_count: usize,
    pub playing_count: usize,
    pub next_file_id: Value,
    pub children: Vec<Node>,
    pub files: Vec<Row>,
    pub all_done: bool,
    pub removable_count: usize,
    pub file_ids: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")] pub season_no: Option<i64>,
    // 内部字段（_finalize 后清除，不序列化）
    #[serde(skip)] pub all_rows: Vec<Row>,
    #[serde(skip)] pub hint: String,
    #[serde(skip)] pub node_season: i64,
    #[serde(skip)] pub titles: Vec<String>,
    #[serde(skip)] pub guesses: Vec<String>,
    #[serde(skip)] pub folders: Vec<String>,
}

impl Node {
    pub fn new(id: String, kind: &str, label: String) -> Self {
        Node {
            id, kind: kind.to_string(), label, sub: String::new(),
            file_count: 0, watched_count: 0, playing_count: 0,
            next_file_id: Value::Null,
            children: Vec::new(), files: Vec::new(),
            all_done: false, removable_count: 0, file_ids: Vec::new(), season_no: None,
            all_rows: Vec::new(), hint: String::new(), node_season: 0,
            titles: Vec::new(), guesses: Vec::new(), folders: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Directory {
    pub path: String,
    pub id: String,
}

impl Directory {
    pub fn from_json(v: &Value) -> Self {
        Directory {
            path: v.get("path").map(py_str).unwrap_or_default(),
            id: v.get("id").map(py_str).unwrap_or_default(),
        }
    }
}
