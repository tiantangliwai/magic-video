//! magic-watchlist：app/watchlist.py 的 Rust 复刻（逐条对齐 Python 行为）。
//!
//! 分两类：
//! - 纯逻辑（parse_sections / preview / match_files / items 的内存匹配）：复用 magic-text；
//! - DB 读写（import_text / add / set_downloaded / move / move_top / rename / remove / items）：
//!   用 magic-db 原语，接收显式 db_path，可在隔离库 parity。
//!
//! 铁律：追剧列表是导入快照；与 media_files/watch_progress 无外键；只隐藏不删播放记录。

use std::collections::{HashMap, HashSet};

use magic_core::util::{py_int, py_splitlines};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(feature = "python")]
pub mod python;

const MAX_FILES_PER_ITEM: usize = 8;
const LOOSE_MAX_HITS: usize = 400;

/// Python `str(text or "")`。
pub fn py_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True".into() } else { "False".into() },
        Some(n @ Value::Number(_)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

/// Python `int(v or 0)` 的容错版。
fn int_or(v: Option<&Value>, default: i64) -> i64 {
    match v {
        None | Some(Value::Null) => default,
        Some(Value::Number(n)) => n.as_i64().unwrap_or_else(|| n.as_f64().map(|f| f as i64).unwrap_or(default)),
        Some(Value::String(s)) => py_int(s).unwrap_or(default),
        Some(Value::Bool(b)) => if *b { 1 } else { 0 },
        _ => default,
    }
}

/// `downloaded in (True, 1, "1", "true", "on")`。
fn truthy_downloaded(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Bool(b)) => if *b { 1 } else { 0 },
        Some(Value::Number(n)) => if n.as_i64() == Some(1) { 1 } else { 0 },
        Some(Value::String(s)) => {
            if matches!(s.as_str(), "1" | "true" | "on") { 1 } else { 0 }
        }
        _ => 0,
    }
}

/// 分段条目：{title, downloaded}。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SectionItem {
    pub title: String,
    pub downloaded: i64,
}

/// `clean_line`：走 magic-text 的 clean_title。
pub fn clean_line(line: &str) -> String {
    magic_text::clean_title(line)
}

fn is_section_head(line: &str) -> Option<i64> {
    // ^\s*(已下载|未下载)\s*[:：]\s*$
    let t = line.trim();
    if let Some(rest) = t.strip_prefix("已下载") {
        if rest.trim_start().starts_with(':') || rest.trim_start().starts_with('：') {
            let after = rest.trim_start().trim_start_matches(|c| c == ':' || c == '：');
            if after.trim().is_empty() {
                return Some(1);
            }
        }
    }
    if let Some(rest) = t.strip_prefix("未下载") {
        if rest.trim_start().starts_with(':') || rest.trim_start().starts_with('：') {
            let after = rest.trim_start().trim_start_matches(|c| c == ':' || c == '：');
            if after.trim().is_empty() {
                return Some(0);
            }
        }
    }
    None
}

/// `parse_sections`：按「已下载：」「未下载：」分段，段内按归一化标题去重，跨段不去重。
pub fn parse_sections(text: &str) -> Vec<SectionItem> {
    let mut section: Option<i64> = None;
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    let mut out = Vec::new();
    for raw in py_splitlines(text) {
        let line = raw.replace('\u{a0}', " ");
        if let Some(sec) = is_section_head(&line) {
            section = Some(sec);
            continue;
        }
        let Some(sec) = section else { continue };
        let title = clean_line(&line);
        if title.is_empty() {
            continue;
        }
        let key_norm = magic_text::normalize(&title);
        if key_norm.is_empty() {
            continue;
        }
        let key = (sec, key_norm);
        if seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        out.push(SectionItem { title, downloaded: sec });
    }
    out
}

/// `preview`：解析统计，不写库。
pub fn preview(text: &str) -> Value {
    let rows = parse_sections(text);
    let total = rows.len();
    let downloaded = rows.iter().filter(|r| r.downloaded != 0).count();
    let pending = total - downloaded;
    let sample: Vec<String> = rows.iter().take(5).map(|r| r.title.clone()).collect();
    serde_json::json!({
        "ok": true,
        "total": total,
        "downloaded": downloaded,
        "pending": pending,
        "sample": sample,
    })
}

/// 媒体检索行（对应 `_media_haystacks()` 产出 + 三个派生字段）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaRow {
    pub id: Value,
    pub filename: String,
    pub path: String,
    pub title_raw: String,
    pub title_guess: String,
    pub title_cn: String,
    pub season_no: Value,
    pub episode_no: Value,
    pub display_title: String,
    pub completed: Value,
    #[serde(default)] pub title_hay: String,
    #[serde(default)] pub full_hay: String,
    #[serde(default)] pub tokens: Vec<String>,
}

impl MediaRow {
    fn from_db(r: &HashMap<String, Value>) -> Self {
        let titles = format!(
            "{} {} {} {}",
            py_str(r.get("filename")), py_str(r.get("title_raw")),
            py_str(r.get("title_guess")), py_str(r.get("title_cn")),
        );
        let full = format!("{} {}", titles, py_str(r.get("path")));
        let tokens: Vec<String> = word_tokens(&titles)
            .into_iter()
            .map(|w| w.to_lowercase())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        MediaRow {
            id: r.get("id").cloned().unwrap_or(Value::Null),
            filename: py_str(r.get("filename")),
            path: py_str(r.get("path")),
            title_raw: py_str(r.get("title_raw")),
            title_guess: py_str(r.get("title_guess")),
            title_cn: py_str(r.get("title_cn")),
            season_no: r.get("season_no").cloned().unwrap_or(Value::Null),
            episode_no: r.get("episode_no").cloned().unwrap_or(Value::Null),
            display_title: py_str(r.get("display_title")),
            completed: r.get("completed").cloned().unwrap_or(Value::Null),
            title_hay: magic_text::normalize(&titles),
            full_hay: magic_text::normalize(&full),
            tokens,
        }
    }
}

/// `[A-Za-z0-9]{3,}` 词元。
fn word_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            cur.push(c);
        } else {
            if cur.chars().count() >= 3 {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.chars().count() >= 3 {
        out.push(cur);
    }
    out
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn cjk_runs(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `_build_anchor_index`：中文二字组 → 命中行。
pub fn build_anchor_index(media: &[MediaRow]) -> HashMap<String, Vec<usize>> {
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, row) in media.iter().enumerate() {
        let chars: Vec<char> = row.full_hay.chars().collect();
        let mut seen: HashSet<String> = HashSet::new();
        for w in chars.windows(2) {
            if !(('\u{4e00}'..='\u{9fff}').contains(&w[0])
                && ('\u{4e00}'..='\u{9fff}').contains(&w[1]))
            {
                continue;
            }
            let gram: String = w.iter().collect();
            if seen.insert(gram.clone()) {
                index.entry(gram).or_default().push(idx);
            }
        }
    }
    index
}

fn anchor_pools(key: &str, map: &HashMap<String, Vec<usize>>) -> Vec<Vec<usize>> {
    let chars: Vec<char> = key.chars().collect();
    let mut anchors: Vec<String> = Vec::new();
    if chars.len() >= 2 {
        anchors.push(chars[..2].iter().collect());
        anchors.push(chars[chars.len() - 2..].iter().collect());
    }
    let mut seen = HashSet::new();
    let mut pools: Vec<Vec<usize>> = Vec::new();
    for a in anchors {
        if !seen.insert(a.clone()) {
            continue;
        }
        if let Some(rows) = map.get(&a) {
            pools.push(rows.clone());
        }
    }
    pools.sort_by_key(|p| p.len());
    pools
}

/// `_loose_keyword`：目录名里与变体用字重合最多的连续中文。
fn loose_keyword(row: &MediaRow, key: &str) -> String {
    let runs = cjk_runs(&row.path);
    if runs.is_empty() {
        return String::new();
    }
    let want: HashSet<char> = key.chars().collect();
    let best = runs
        .iter()
        .max_by(|a, b| {
            let sa = a.chars().collect::<HashSet<_>>().intersection(&want).count();
            let sb = b.chars().collect::<HashSet<_>>().intersection(&want).count();
            (sa, a.chars().count()).cmp(&(sb, b.chars().count()))
        })
        .unwrap();
    let overlap = best.chars().collect::<HashSet<_>>().intersection(&want).count();
    if overlap >= magic_text::LOOSE_MIN_CJK {
        best.clone()
    } else {
        String::new()
    }
}

/// `_loose_match`：词序不同的同一译名兜底。返回 (命中行下标, 搜索词)。
fn loose_match(title: &str, media: &[MediaRow], anchor: &HashMap<String, Vec<usize>>) -> (Vec<usize>, String) {
    for variant in magic_text::query_variants(title, 6) {
        let key = magic_text::normalize(&variant);
        if key.chars().count() < magic_text::LOOSE_MIN_CJK {
            continue;
        }
        for pool in anchor_pools(&key, anchor) {
            let found: Vec<usize> = pool
                .into_iter()
                .filter(|&i| magic_text::loose_title_hit(&key, &media[i].full_hay))
                .collect();
            if !found.is_empty() && found.len() <= LOOSE_MAX_HITS {
                let kw = loose_keyword(&media[found[0]], &key);
                return (found, if kw.is_empty() { variant } else { kw });
            }
        }
    }
    (Vec::new(), String::new())
}

/// `match_files` 的返回：(命中数, 展示行, 命中关键词)。
pub struct MatchResult {
    pub count: usize,
    pub shown: Vec<Value>,
    pub keyword: String,
}

/// `match_files`：关键词优先级逐个试，第一个命中即采用；全落空走词序兜底。
pub fn match_files(title: &str, media: &[MediaRow]) -> MatchResult {
    let anchor = build_anchor_index(media);
    match_files_with_anchor(title, media, &anchor)
}

/// 复用已建好的 anchor 索引：批量匹配（如「看过的列表」逐条匹配本地文件）时，
/// 索引必须整批只建一次。旧实现每调一次 match_files 就重建一次 2105 行的索引，
/// 138 条看过的记录 = 138 次重建，实测剧集墙首屏要多花 10 秒。
pub fn match_files_with_anchor(
    title: &str,
    media: &[MediaRow],
    anchor: &HashMap<String, Vec<usize>>,
) -> MatchResult {
    let mut hits: Vec<usize> = Vec::new();
    let mut keyword = String::new();
    for variant in magic_text::query_variants(title, 6) {
        let key = magic_text::normalize(&variant);
        if key.chars().count() < 2 {
            continue;
        }
        let latin = !has_cjk(&variant);
        let weak_latin = latin && key.chars().count() < 7;
        let found: Vec<usize> = media
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                if weak_latin {
                    row.tokens.iter().any(|t| t == &key)
                } else if key.chars().count() >= 3 {
                    row.full_hay.contains(&key)
                } else {
                    row.title_hay.contains(&key)
                }
            })
            .map(|(i, _)| i)
            .collect();
        if !found.is_empty() {
            hits = found;
            keyword = variant;
            break;
        }
    }
    if hits.is_empty() {
        let (found, kw) = loose_match(title, media, &anchor);
        hits = found;
        keyword = kw;
    }
    if hits.is_empty() {
        return MatchResult { count: 0, shown: Vec::new(), keyword: String::new() };
    }
    // 稳定排序：季 / 集 / filename
    hits.sort_by(|&a, &b| {
        let ra = &media[a];
        let rb = &media[b];
        let ka = (int_or(Some(&ra.season_no), 0), int_or(Some(&ra.episode_no), 0), ra.filename.clone());
        let kb = (int_or(Some(&rb.season_no), 0), int_or(Some(&rb.episode_no), 0), rb.filename.clone());
        ka.cmp(&kb)
    });
    let shown = hits
        .iter()
        .take(MAX_FILES_PER_ITEM)
        .map(|&i| {
            let r = &media[i];
            serde_json::json!({
                "id": r.id,
                "filename": r.filename,
                "path": r.path,
                "display_title": r.display_title,
                "episode_no": r.episode_no,
                "completed": r.completed,
            })
        })
        .collect();
    MatchResult { count: hits.len(), shown, keyword }
}

/// ---- DB 读写（用 magic-db 原语，接收 db_path） ----

fn params(v: &[Value]) -> Vec<Value> {
    v.to_vec()
}

/// `import_text`：写库。replace=True 先清空。
pub fn import_text(db_path: &str, text: &str, replace: bool, defaults: &HashMap<String, String>) -> Result<Value, String> {
    let rows = parse_sections(text);
    if rows.is_empty() {
        return Ok(serde_json::json!({"ok": false, "error": "没解析到条目；请确认文本里有「已下载：」和「未下载：」两行"}));
    }
    magic_db::init_db(db_path, defaults)?;
    let mut existing: HashSet<(i64, String)> = HashSet::new();
    let mut order: i64 = 0;
    if replace {
        magic_db::execute(db_path, "DELETE FROM watchlist", &[])?;
    } else {
        for r in magic_db::rows(db_path, "SELECT title, downloaded FROM watchlist", &[])? {
            existing.insert((
                int_or(r.get("downloaded"), 0),
                magic_text::normalize(&py_str(r.get("title"))),
            ));
        }
        order = int_or(Some(&magic_db::scalar(db_path, "SELECT COALESCE(MAX(sort_order), 0) FROM watchlist", &[])?), 0);
    }
    let now = magic_db::now();
    let mut added = 0i64;
    let mut skipped = 0i64;
    for item in &rows {
        let key = (item.downloaded, magic_text::normalize(&item.title));
        if existing.contains(&key) {
            skipped += 1;
            continue;
        }
        existing.insert(key);
        order += 1;
        magic_db::execute(
            db_path,
            "INSERT INTO watchlist(title, downloaded, sort_order, source, created_at, updated_at) VALUES (?, ?, ?, 'manual', ?, ?)",
            &params(&[
                Value::String(item.title.clone()),
                Value::Number(item.downloaded.into()),
                Value::Number(order.into()),
                Value::String(now.clone()),
                Value::String(now.clone()),
            ]),
        )?;
        added += 1;
    }
    let total = int_or(Some(&magic_db::scalar(db_path, "SELECT COUNT(*) FROM watchlist", &[])?), 0);
    let downloaded = int_or(Some(&magic_db::scalar(db_path, "SELECT COUNT(*) FROM watchlist WHERE downloaded=1", &[])?), 0);
    let pending = int_or(Some(&magic_db::scalar(db_path, "SELECT COUNT(*) FROM watchlist WHERE downloaded=0", &[])?), 0);
    Ok(serde_json::json!({
        "ok": true, "added": added, "skipped": skipped, "total": total,
        "downloaded": downloaded, "pending": pending,
    }))
}

pub fn add(db_path: &str, title: &str, downloaded: &Value, defaults: &HashMap<String, String>) -> Result<Value, String> {
    let text = clean_line(title);
    if text.is_empty() {
        return Ok(serde_json::json!({"ok": false, "error": "标题不能为空"}));
    }
    magic_db::init_db(db_path, defaults)?;
    let order = int_or(Some(&magic_db::scalar(db_path, "SELECT COALESCE(MAX(sort_order), 0) FROM watchlist", &[])?), 0) + 1;
    let flag = truthy_downloaded(Some(downloaded));
    let now = magic_db::now();
    magic_db::execute(
        db_path,
        "INSERT INTO watchlist(title, downloaded, sort_order, source, created_at, updated_at) VALUES (?, ?, ?, 'manual', ?, ?)",
        &params(&[
            Value::String(text), Value::Number(flag.into()), Value::Number(order.into()),
            Value::String(now.clone()), Value::String(now),
        ]),
    )?;
    Ok(serde_json::json!({"ok": true, "order": order}))
}

pub fn set_downloaded(db_path: &str, item_id: &Value, downloaded: &Value) -> Result<Value, String> {
    let flag = truthy_downloaded(Some(downloaded));
    let row = magic_db::row(db_path, "SELECT id FROM watchlist WHERE id = ?", &params(&[item_id.clone()]))?;
    let Some(row) = row else {
        return Ok(serde_json::json!({"ok": false, "error": "条目不存在"}));
    };
    magic_db::execute(
        db_path,
        "UPDATE watchlist SET downloaded = ?, updated_at = ? WHERE id = ?",
        &params(&[
            Value::Number(flag.into()), Value::String(magic_db::now()), row.get("id").cloned().unwrap_or(Value::Null),
        ]),
    )?;
    Ok(serde_json::json!({"ok": true, "downloaded": flag}))
}

pub fn rename(db_path: &str, item_id: &Value, title: &str) -> Result<Value, String> {
    let text = clean_line(title);
    if text.is_empty() {
        return Ok(serde_json::json!({"ok": false, "error": "标题不能为空"}));
    }
    let row = magic_db::row(db_path, "SELECT id FROM watchlist WHERE id = ?", &params(&[item_id.clone()]))?;
    let Some(row) = row else {
        return Ok(serde_json::json!({"ok": false, "error": "条目不存在"}));
    };
    magic_db::execute(
        db_path,
        "UPDATE watchlist SET title = ?, updated_at = ? WHERE id = ?",
        &params(&[Value::String(text.clone()), Value::String(magic_db::now()), row.get("id").cloned().unwrap_or(Value::Null)]),
    )?;
    Ok(serde_json::json!({"ok": true, "title": text}))
}

pub fn remove(db_path: &str, item_id: &Value) -> Result<Value, String> {
    let row = magic_db::row(db_path, "SELECT id FROM watchlist WHERE id = ?", &params(&[item_id.clone()]))?;
    let Some(row) = row else {
        return Ok(serde_json::json!({"ok": false, "error": "条目不存在"}));
    };
    magic_db::execute(db_path, "DELETE FROM watchlist WHERE id = ?", &params(&[row.get("id").cloned().unwrap_or(Value::Null)]))?;
    Ok(serde_json::json!({"ok": true}))
}

pub fn move_item(db_path: &str, item_id: &Value, delta: &Value) -> Result<Value, String> {
    let row = magic_db::row(
        db_path,
        "SELECT id, downloaded, sort_order FROM watchlist WHERE id = ?",
        &params(&[item_id.clone()]),
    )?;
    let Some(row) = row else {
        return Ok(serde_json::json!({"ok": false, "error": "条目不存在"}));
    };
    let step = if int_or(Some(delta), 0) > 0 { 1 } else { -1 };
    let op = if step > 0 { "> ?" } else { "< ?" };
    let order_by = if step > 0 { "ASC" } else { "DESC" };
    let sql = format!(
        "SELECT id, sort_order FROM watchlist WHERE downloaded = ? AND id <> ? AND sort_order {} ORDER BY sort_order {} LIMIT 1",
        op, order_by
    );
    let other = magic_db::row(
        db_path, &sql,
        &params(&[
            row.get("downloaded").cloned().unwrap_or(Value::Null),
            row.get("id").cloned().unwrap_or(Value::Null),
            row.get("sort_order").cloned().unwrap_or(Value::Null),
        ]),
    )?;
    let Some(other) = other else {
        return Ok(serde_json::json!({"ok": true, "moved": false}));
    };
    let now = Value::String(magic_db::now());
    magic_db::execute(
        db_path, "UPDATE watchlist SET sort_order = ?, updated_at = ? WHERE id = ?",
        &params(&[other.get("sort_order").cloned().unwrap_or(Value::Null), now.clone(), row.get("id").cloned().unwrap_or(Value::Null)]),
    )?;
    magic_db::execute(
        db_path, "UPDATE watchlist SET sort_order = ?, updated_at = ? WHERE id = ?",
        &params(&[row.get("sort_order").cloned().unwrap_or(Value::Null), now, other.get("id").cloned().unwrap_or(Value::Null)]),
    )?;
    Ok(serde_json::json!({"ok": true, "moved": true}))
}

pub fn move_top(db_path: &str, item_id: &Value) -> Result<Value, String> {
    let row = magic_db::row(
        db_path,
        "SELECT id, downloaded, sort_order FROM watchlist WHERE id = ?",
        &params(&[item_id.clone()]),
    )?;
    let Some(row) = row else {
        return Ok(serde_json::json!({"ok": false, "error": "条目不存在"}));
    };
    let top = magic_db::scalar(
        db_path, "SELECT MIN(sort_order) FROM watchlist WHERE downloaded = ?",
        &params(&[row.get("downloaded").cloned().unwrap_or(Value::Null)]),
    )?;
    let cur = int_or(row.get("sort_order"), 0);
    if top.is_null() || cur <= int_or(Some(&top), i64::MAX) {
        return Ok(serde_json::json!({"ok": true, "moved": false, "already_top": true}));
    }
    magic_db::execute(
        db_path, "UPDATE watchlist SET sort_order = ?, updated_at = ? WHERE id = ?",
        &params(&[
            Value::Number((int_or(Some(&top), 0) - 1).into()),
            Value::String(magic_db::now()),
            row.get("id").cloned().unwrap_or(Value::Null),
        ]),
    )?;
    Ok(serde_json::json!({"ok": true, "moved": true}))
}

/// `_media_haystacks`：读全库 + 黑名单过滤（state 由调用方注入）+ 派生字段。
/// 黑名单在这里用 Rust 精筛一次，不再展开成上百个 GLOB/LIKE 条件交给 SQLite：
/// 追剧列表每次都要扫全库，那段 SQL 粗筛曾是 300ms 级的主要来源。
pub fn media_haystacks(
    db_path: &str,
    state: &magic_blacklist::State,
    _defaults: &HashMap<String, String>,
) -> Result<Vec<MediaRow>, String> {
    let rows = magic_db::rows(db_path, concat!(
        "SELECT f.id, f.filename, f.path, f.title_raw, f.title_guess, f.title_cn, ",
        "f.season_no, f.episode_no, ",
        "COALESCE(f.title_cn, f.title_guess, f.filename) AS display_title, ",
        "COALESCE(p.completed, 0) AS completed ",
        "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id ",
        "WHERE COALESCE(f.deleted_at, '') = ''"
    ), &[])?;
    if state.active() {
        let keys = magic_blacklist::filter_default_keys();
        let mut kept = Vec::with_capacity(rows.len());
        for row in rows {
            let parts: Vec<String> = keys.iter()
                .filter(|k| row.contains_key(*k))
                .map(|k| py_str(row.get(k)))
                .collect();
            if magic_blacklist::match_text(&parts.join("\n"), state)
                || magic_blacklist::path_hit(&py_str(row.get("path")), state)
            {
                continue;
            }
            kept.push(row);
        }
        Ok(kept.iter().map(MediaRow::from_db).collect())
    } else {
        Ok(rows.iter().map(MediaRow::from_db).collect())
    }
}

/// `items`：追剧列表全量 + 本地匹配。
pub fn items(
    db_path: &str,
    keyword: &str,
    media: &[MediaRow],
    defaults: &HashMap<String, String>,
) -> Result<Value, String> {
    let _ = defaults;
    magic_db::init_db(db_path, &HashMap::new())?;
    let rows = magic_db::rows(
        db_path,
        "SELECT id, title, downloaded, sort_order, note, source, created_at FROM watchlist ORDER BY sort_order ASC, id ASC",
        &[],
    )?;
    let kw = magic_text::normalize(keyword);
    // 锚点索引整批只建一次：旧实现每部剧都重建 2105 行索引，874 部 ≈ 35 秒。
    let anchor = build_anchor_index(media);
    let mut out: Vec<Value> = Vec::new();
    for r in &rows {
        let title = py_str(r.get("title"));
        if !kw.is_empty() && !magic_text::normalize(&title).contains(&kw) {
            continue;
        }
        let m = match_files_with_anchor(&title, media, &anchor);
        let mut item = r.clone();
        item.insert("downloaded".into(), Value::Number(int_or(r.get("downloaded"), 0).into()));
        item.insert("match_count".into(), Value::Number(m.count.into()));
        item.insert("files".into(), Value::Array(m.shown));
        item.insert("search_keyword".into(), Value::String(m.keyword));
        let map: serde_json::Map<String, Value> = item.into_iter().collect();
        out.push(Value::Object(map));
    }
    let total = rows.len();
    let total_d = rows.iter().filter(|r| int_or(r.get("downloaded"), 0) == 1).count();
    let matched = out.iter().filter(|r| int_or(r.get("match_count"), 0) != 0).count();
    Ok(serde_json::json!({
        "ok": true, "items": out,
        "total": total, "downloaded": total_d, "pending": total - total_d,
        "matched": matched,
    }))
}
