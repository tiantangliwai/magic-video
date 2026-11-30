//! magic-io：app/listimport.py 与 app/backup.py 的纯逻辑复刻（逐条对齐 Python）。
//!
//! 覆盖：格式检测、MAL XML / Bangumi JSON 解析、记录构造、备份行规整与文件名清洗。
//! 不覆盖：文件 IO / 大事务 / importer.parse_text（含在线匹配）——保留 Python。

use serde_json::{json, Map, Value};

#[cfg(feature = "python")]
pub mod python;

const MAL_STATUS: &[(&str, &str)] = &[
    ("watching", "在看"), ("completed", "看完"), ("on-hold", "搁置"),
    ("dropped", "抛弃"), ("plan to watch", "想看"),
];

/// `detect_format`：按扩展名 + 内容特征。宁可退回 text。
pub fn detect_format(filename: &str, text: &str) -> String {
    let name = filename.to_lowercase();
    let body = text.trim_start();
    if name.ends_with(".xml") || body.starts_with("<?xml") || body.starts_with("<myanimelist") {
        return "mal_xml".to_string();
    }
    if name.ends_with(".json") || body.starts_with('{') || body.starts_with('[') {
        return "bangumi_json".to_string();
    }
    "text".to_string()
}

/// Python `int(float(str(value).strip()))`，失败为 0。
/// Python 的 `float()` / `int()` 都接受 Unicode 十进制数字（全角"１２"），
/// 先用 NFKC 归一化再解析，对齐 `magic-core::util::py_int` 的做法。
pub fn to_int(value: Option<&Value>) -> i64 {
    let s = match value {
        None | Some(Value::Null) => return 0,
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => if *b { "True".into() } else { "False".into() },
        Some(other) => other.to_string(),
    };
    let normalized = magic_core::util::nfkc(&s);
    match normalized.parse::<f64>() {
        Ok(f) => f as i64,
        Err(_) => 0,
    }
}

fn status_name(map: &[(&str, &str)], key: &str) -> String {
    map.iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| (*v).to_string())
        .unwrap_or_else(|| key.to_string())
}

/// `_record`：用 magic-core 的 make_record 构造 + 外部清单字段。
#[allow(clippy::too_many_arguments)]
fn record(
    title: &str,
    title_cn: &str,
    season: Option<i64>,
    ep_from: Option<i64>,
    ep_to: Option<i64>,
    note: &str,
    external_id: Option<i64>,
    ext_status: &str,
    ext_progress: Option<i64>,
    ext_total: Option<i64>,
    ext_score: Option<i64>,
    fmt: &str,
    raw_text: &str,
) -> Value {
    let base = magic_core::make_record(if raw_text.is_empty() { title } else { raw_text }, title, season, ep_from, ep_to);
    let mut rec: Map<String, Value> = serde_json::to_value(&base)
        .unwrap_or_else(|_| json!({}))
        .as_object()
        .cloned()
        .unwrap_or_default();
    let cn = if !title_cn.is_empty() && title_cn != rec.get("title").and_then(Value::as_str).unwrap_or("") {
        title_cn.to_string()
    } else {
        rec.get("title_cn").and_then(Value::as_str).unwrap_or("").to_string()
    };
    rec.insert("title_cn".into(), Value::String(cn));
    rec.insert("note".into(), Value::String(note.to_string()));
    rec.insert("external_id".into(), external_id.map(Value::from).unwrap_or(Value::Null));
    rec.insert("ext_status".into(), Value::String(ext_status.to_string()));
    rec.insert("ext_progress".into(), ext_progress.map(Value::from).unwrap_or(Value::Null));
    rec.insert("ext_total".into(), ext_total.map(Value::from).unwrap_or(Value::Null));
    rec.insert("ext_score".into(), ext_score.map(Value::from).unwrap_or(Value::Null));
    rec.insert("fmt".into(), Value::String(fmt.to_string()));
    Value::Object(rec)
}

/// `parse_mal_xml`：解析 MyAnimeList animelist.xml。
pub fn parse_mal_xml(text: &str) -> Value {
    let doc = match roxmltree::Document::parse(text) {
        Ok(d) => d,
        Err(exc) => {
            return json!({"ok": false, "records": [], "warnings": [format!("XML 解析失败：{}", exc)]});
        }
    };
    let nodes: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("anime")).collect();
    if nodes.is_empty() {
        return json!({"ok": false, "records": [], "warnings": ["没有找到 <anime> 条目，请确认是 MAL 导出的 animelist.xml"]});
    }
    let mut records = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for node in nodes {
        let text_of = |tag: &str| -> String {
            node.children()
                .find(|n| n.is_element() && n.has_tag_name(tag))
                .and_then(|n| n.text())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let title = text_of("series_title");
        if title.is_empty() {
            warnings.push("跳过一条没有 series_title 的条目".to_string());
            continue;
        }
        let watched = to_int(Some(Value::String(text_of("my_watched_episodes"))).as_ref());
        let total = to_int(Some(Value::String(text_of("series_episodes"))).as_ref());
        let raw_status = text_of("my_status");
        let status = status_name(MAL_STATUS, &raw_status.to_lowercase());
        let mut notes: Vec<String> = Vec::new();
        if !status.is_empty() {
            notes.push(status.clone());
        }
        if total != 0 {
            notes.push(format!("共 {} 集", total));
        }
        records.push(record(
            &title, "", None,
            if watched > 0 { Some(1) } else { None },
            if watched > 0 { Some(watched) } else { None },
            &notes.join(" · "),
            match to_int(Some(Value::String(text_of("series_animedb_id"))).as_ref()) { 0 => None, v => Some(v) },
            &status, Some(watched), Some(total),
            match to_int(Some(Value::String(text_of("my_score"))).as_ref()) { 0 => None, v => Some(v) },
            "mal_xml", &title,
        ));
    }
    json!({"ok": true, "records": records, "warnings": warnings})
}

/// `_load_json_items`：整份 JSON 数组 / 单对象 / JSONL → 条目列表。
fn load_json_items(text: &str) -> Option<Vec<Value>> {
    let body = text.trim();
    if body.is_empty() {
        return None;
    }
    if let Ok(data) = serde_json::from_str::<Value>(body) {
        match data {
            Value::Array(a) => return Some(a),
            Value::Object(m) => {
                for key in ["data", "items", "list", "collections", "anime"] {
                    if let Some(Value::Array(a)) = m.get(key) {
                        return Some(a.clone());
                    }
                }
                return Some(vec![Value::Object(m)]);
            }
            _ => {}
        }
    }
    // JSONL
    let mut items = Vec::new();
    for line in body.lines() {
        let line = line.trim().trim_end_matches(',');
        if line.is_empty() || line == "[" || line == "]" {
            continue;
        }
        if let Ok(item) = serde_json::from_str::<Value>(line) {
            items.push(item);
        }
    }
    if items.is_empty() { None } else { Some(items) }
}

/// `parse_bangumi_json`：Bangumi Takeout 收藏数据。
pub fn parse_bangumi_json(text: &str) -> Value {
    let Some(items) = load_json_items(text) else {
        return json!({"ok": false, "records": [], "warnings": ["JSON 解析失败：既不是数组，也不是每行一个对象的 JSONL"]});
    };
    let mut records = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for item in items {
        let Value::Object(m) = item else { continue };
        let subject = match m.get("subject") {
            Some(Value::Object(sm)) => sm.clone(),
            _ => m.clone(),
        };
        let title = subject.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if title.is_empty() {
            warnings.push("跳过一条没有作品名的条目".to_string());
            continue;
        }
        let cn = subject.get("name_cn").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let total = to_int(subject.get("eps"));
        let progress = to_int(m.get("ep_status"));
        let status_code = to_int(m.get("status"));
        let status = match status_code {
            1 => "想看", 2 => "在看", 3 => "看过", 4 => "搁置", 5 => "抛弃", _ => "",
        };
        let mut notes: Vec<String> = Vec::new();
        if !status.is_empty() {
            notes.push(status.to_string());
        }
        if total != 0 {
            notes.push(format!("共 {} 集", total));
        }
        records.push(record(
            &title, &cn, None,
            if progress > 0 { Some(1) } else { None },
            if progress > 0 { Some(progress) } else { None },
            &notes.join(" · "),
            match to_int(subject.get("id")) { 0 => None, v => Some(v) },
            status, Some(progress), Some(total),
            match to_int(m.get("rating")) { 0 => None, v => Some(v) },
            "bangumi_json", &title,
        ));
    }
    json!({"ok": true, "records": records, "warnings": warnings})
}

/// `parse_any`：按格式解析。text 分支的 importer.parse_text 保留 Python（含在线匹配）。
/// Python 侧 `parse_any` 无论哪个分支都会写 `result["format"] = fmt`，这里对齐。
pub fn parse_any(filename: &str, text: &str) -> Value {
    let fmt = detect_format(filename, text);
    let mut result = if fmt == "mal_xml" {
        parse_mal_xml(text)
    } else if fmt == "bangumi_json" {
        parse_bangumi_json(text)
    } else {
        // text 分支不能在纯逻辑层复刻（依赖在线词典），返回特殊标记让代理转 Python。
        return json!({"ok": true, "records": [], "warnings": [], "format": "text", "delegate_to_python": true});
    };
    if let Value::Object(m) = &mut result {
        m.insert("format".into(), Value::String(fmt));
    }
    result
}

/// `load_json_items_json`：暴露给 parity 的 _load_json_items 包装。
pub fn load_json_items_json(text: &str) -> Value {
    match load_json_items(text) {
        Some(items) => json!(items),
        None => Value::Null,
    }
}

/// backup `_normalize_rows`：把备份行整理成 (列名, 值元组列表)，只保留真实列。
pub fn normalize_rows(raw: Option<&Value>, columns: &[String]) -> (Vec<String>, Vec<Vec<Value>>) {
    let Some(Value::Array(arr)) = raw else { return (Vec::new(), Vec::new()) };
    let rows: Vec<&Map<String, Value>> = arr.iter().filter_map(|x| x.as_object()).collect();
    let used: Vec<String> = columns
        .iter()
        .filter(|c| rows.iter().any(|row| row.contains_key(c.as_str())))
        .cloned()
        .collect();
    let values: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| used.iter().map(|c| row.get(c).cloned().unwrap_or(Value::Null)).collect())
        .collect();
    (used, values)
}

/// backup `_safe_folder`：文件名安全化。
/// 对齐 Python `str(title).translate(_WINDOWS_BAD).strip(" .")` +
/// `(name or "未命名")[:80]`：先替换非法字符，再剥首尾空格与点，空则回退，最后截 80 字符。
pub fn safe_folder(title: &str) -> String {
    let translated: String = title
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let stripped = magic_core::util::strip_chars(&translated, " .");
    let name = if stripped.is_empty() { "未命名" } else { stripped };
    name.chars().take(80).collect()
}
