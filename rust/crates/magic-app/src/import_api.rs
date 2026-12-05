//! 导入 / 词典 / 清单清洗 API（任务 57 续）。
//! 只迁移纯 DB + 字符串方法，零 Python 运行时；在线匹配（preview/rematch）留后续批次。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct ImportCtx {
    pub db_path: String,
    pub resource_dir: PathBuf,
}

impl ImportCtx {
    pub fn new(resource_dir: &PathBuf, data_dir: &PathBuf) -> Self {
        Self {
            db_path: data_dir.join("library.db").to_string_lossy().to_string(),
            resource_dir: resource_dir.clone(),
        }
    }
}

fn arg<'a>(args: &'a [Value], idx: usize) -> &'a Value {
    args.get(idx).unwrap_or(&Value::Null)
}

/// 统一接 `Value::get()` 的 Option，避免每处 unwrap。
fn sval(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn ival(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or_else(|_| {
            s.trim().parse::<f64>().map(|f| f as i64).unwrap_or(0)
        }),
        Some(Value::Bool(b)) => i64::from(*b),
        _ => 0,
    }
}

fn str_arg(args: &[Value], idx: usize) -> String {
    sval(Some(arg(args, idx)))
}

fn int_arg(args: &[Value], idx: usize) -> i64 {
    ival(Some(arg(args, idx)))
}

/// 对齐 Python `dry_run in (True, 1, "1", "true", "on")`。
fn bool_arg(args: &[Value], idx: usize) -> bool {
    match arg(args, idx) {
        Value::Bool(b) => *b,
        Value::Number(n) => ival(Some(&Value::Number(n.clone()))) != 0,
        Value::String(s) => matches!(s.as_str(), "1" | "true" | "True" | "on"),
        _ => false,
    }
}

/// 对齐 `_JUNK_TITLE_RE = ^[\s\-–—~～。·、,，]*完?[\s。·]*$`。
fn junk_title(text: &str) -> bool {
    let lead = |c: char| {
        c.is_whitespace()
            || matches!(c, '-' | '–' | '—' | '~' | '～' | '。' | '·' | '、' | ',' | '，')
    };
    let tail = |c: char| c.is_whitespace() || matches!(c, '。' | '·');
    let rest = text.trim_matches(lead);
    let rest = rest.strip_prefix('完').unwrap_or(rest);
    rest.trim_matches(tail).is_empty()
}

fn expand_user(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        if let Ok(home) = std::env::var("USERPROFILE") {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}

/// 读取随包离线词典，产出与 metadata._entry 同构的条目。
fn builtin_items(ctx: &ImportCtx) -> Vec<Value> {
    let path = ctx.resource_dir.join("assets").join("data").join("aliases_builtin.json");
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let parsed: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let items = match parsed.get("items").and_then(|v| v.as_array()) {
        Some(a) => a,
        None => match parsed.as_array() { Some(a) => a, None => return Vec::new() },
    };
    items
        .iter()
        .filter_map(|it| {
            let cn = sval(it.get("cn")).trim().to_string();
            if cn.is_empty() {
                return None;
            }
            let orig = sval(it.get("orig"));
            let aliases = it.get("aliases").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            Some(json!({
                "title_cn": cn,
                "title_orig": orig,
                "bgm_id": it.get("bgm").cloned().unwrap_or(Value::Null),
                "season_no": it.get("season").cloned().unwrap_or(Value::Null),
                "aliases": aliases,
            }))
        })
        .collect()
}

/// 对齐 metadata.ensure_builtin_loaded：INSERT OR IGNORE，不覆盖用户修正。
/// 启动时一次性读已有键 + 一个事务写缺失项；旧实现每个 key 都开两次 SQLite
/// 连接（SELECT + INSERT），几千词条能把冷启动拖到 2 秒以上。
pub(crate) fn ensure_builtin_loaded(ctx: &ImportCtx) {
    let existing_alias: std::collections::HashSet<String> = magic_db::rows(
        &ctx.db_path, "SELECT lower(raw_title) AS k FROM name_alias", &[],
    ).unwrap_or_default().into_iter()
        .filter_map(|r| r.get("k").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let existing_subject: std::collections::HashSet<String> = magic_db::rows(
        &ctx.db_path, "SELECT CAST(bgm_id AS TEXT) AS k FROM subjects WHERE bgm_id IS NOT NULL", &[],
    ).unwrap_or_default().into_iter()
        .filter_map(|r| r.get("k").and_then(|v| v.as_str()).map(str::to_string))
        .collect();

    let mut stmts: Vec<(String, Vec<Value>)> = Vec::new();
    let mut queued_alias: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut queued_subject: std::collections::HashSet<String> = std::collections::HashSet::new();

    for entry in builtin_items(ctx) {
        let cn = sval(entry.get("title_cn"));
        let orig = sval(entry.get("title_orig"));
        let mut keys = vec![orig.clone(), cn.clone()];
        if let Some(aliases) = entry.get("aliases").and_then(|v| v.as_array()) {
            keys.extend(aliases.iter().map(|v| sval(Some(v))));
        }
        for key in keys {
            let key = key.trim().to_string();
            if key.is_empty() { continue; }
            let lower = key.to_lowercase();
            if existing_alias.contains(&lower) || !queued_alias.insert(lower) { continue; }
            stmts.push((
                "INSERT OR IGNORE INTO name_alias(raw_title, title_cn, title_orig, source, verified) \
                 VALUES (?, ?, ?, 'builtin', 1)".to_string(),
                vec![json!(key), json!(cn),
                     json!(if orig.is_empty() { Value::Null } else { Value::String(orig.clone()) })],
            ));
        }
        let bgm = entry.get("bgm_id").cloned().unwrap_or(Value::Null);
        if bgm.is_null() { continue; }
        let bgm_key = bgm.to_string();
        if existing_subject.contains(&bgm_key) || !queued_subject.insert(bgm_key) { continue; }
        stmts.push((
            "INSERT INTO subjects(bgm_id, title_cn, title_orig, season_no, source, confidence, verified) \
             VALUES (?, ?, ?, ?, 'builtin', 0.9, 1)".to_string(),
            vec![bgm, json!(cn),
                 json!(if orig.is_empty() { Value::Null } else { Value::String(orig.clone()) }),
                 entry.get("season_no").cloned().unwrap_or(Value::Null)],
        ));
    }
    if !stmts.is_empty() {
        let _ = magic_db::transaction_immediate(&ctx.db_path, &stmts);
    }
}

/// 对齐 metadata.remember：user/manual 优先级最高，不被词典覆盖。
fn remember_to(ctx: &ImportCtx, raw_title: &str, title_cn: &str) {
    let raw_title = raw_title.trim();
    let title_cn = title_cn.trim();
    if raw_title.is_empty() || title_cn.is_empty() {
        return;
    }
    let _ = magic_db::execute(
        &ctx.db_path,
        "INSERT INTO name_alias(raw_title, title_cn, title_orig, source, verified) \
         VALUES (?, ?, NULL, 'user', 1) \
         ON CONFLICT(raw_title) DO UPDATE SET \
         title_cn = excluded.title_cn, title_orig = excluded.title_orig, \
         source = excluded.source, verified = excluded.verified \
         WHERE name_alias.source NOT IN ('user', 'manual') \
            OR excluded.source IN ('user', 'manual')",
        &[json!(raw_title), json!(title_cn)],
    );
}

/// 对齐 importer.clear_sync_ignored：用户主动重导入时解除「不再同步」标记。
fn clear_sync_ignored(ctx: &ImportCtx, title: &str, season: &Value) {
    if title.trim().is_empty() {
        return;
    }
    let raw = magic_db::get_setting(
        &ctx.db_path, "watched_sync_ignored", Some(&json!("[]")), &HashMap::new(),
    ).ok().flatten().unwrap_or_else(|| "[]".to_string());
    let mut keys: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    let season_text = match season {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let key = magic_core::sync_key(Some(title), Some(&season_text));
    if let Some(pos) = keys.iter().position(|k| k == &key) {
        keys.remove(pos);
        let _ = magic_db::set_setting(
            &ctx.db_path, "watched_sync_ignored",
            &serde_json::to_string(&keys).unwrap_or_else(|_| "[]".to_string()),
        );
    }
}

/// 对齐 importer._key：四元组判重。
fn dedup_key(rec: &Value) -> (String, i64, i64, i64) {
    (
        sval(rec.get("title")).to_lowercase(),
        ival(rec.get("season_no")),
        ival(rec.get("episode_from")),
        ival(rec.get("episode_to")),
    )
}

/// importer.commit 的 Rust 实现；source 由调用方指定（manual / listimport）。
fn commit_records(ctx: &ImportCtx, records: &[Value], source: &str, skip_unmatched: bool) -> Value {
    ensure_builtin_loaded(ctx);
    let mut inserted = 0i64;
    let mut skipped = 0i64;
    let mut learned = 0i64;
    let mut pending = 0i64;

    for rec in records {
        let raw_title = sval(rec.get("title"));
        let guard = magic_core::clean_watched_title(Some(&raw_title));
        let rec: Value = if !guard.is_empty() && guard != raw_title {
            let mut copy = rec.clone();
            let cn_current = sval(rec.get("title_cn"));
            let cn_or_raw = if cn_current.is_empty() { raw_title.clone() } else { cn_current };
            if cn_or_raw.trim() == raw_title {
                copy["title_cn"] = json!(guard);
            }
            copy["title"] = json!(guard);
            copy
        } else {
            rec.clone()
        };

        let (title_lower, season, ep_from, ep_to) = dedup_key(&rec);
        let exists = magic_db::scalar(
            &ctx.db_path,
            "SELECT COUNT(*) FROM watched_list WHERE lower(title) = ? AND \
             COALESCE(season_no,0) = ? AND COALESCE(episode_from,0) = ? AND COALESCE(episode_to,0) = ?",
            &[json!(title_lower), json!(season), json!(ep_from), json!(ep_to)],
        ).ok().and_then(|v| v.as_i64()).unwrap_or(0);
        if exists > 0 {
            skipped += 1;
            continue;
        }

        let title = sval(rec.get("title"));
        let title_cn = sval(rec.get("title_cn")).trim().to_string();
        let title_cn = if title_cn.is_empty() { title.trim().to_string() } else { title_cn };
        let cn = sval(rec.get("cn_edited"));
        let cn_edited = matches!(cn.as_str(), "1" | "true" | "True" | "on")
            || rec.get("cn_edited").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut match_by = sval(rec.get("match_by"));
        if match_by.is_empty() {
            match_by = "none".to_string();
        }
        if cn_edited && !title_cn.is_empty() && title_cn != title {
            remember_to(ctx, &title, &title_cn);
            match_by = "user".to_string();
            learned += 1;
        }
        let mut status = "watched".to_string();
        if match_by == "none" {
            if skip_unmatched {
                skipped += 1;
                continue;
            }
            status = "pending_review".to_string();
            pending += 1;
        }
        let note = sval(rec.get("note"));
        let _ = magic_db::execute(
            &ctx.db_path,
            "INSERT INTO watched_list(raw_text, title, title_cn, match_by, season_no, \
             episode_from, episode_to, source, note, status) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[rec.get("raw_text").cloned().unwrap_or(Value::Null), json!(title), json!(title_cn),
              json!(match_by), rec.get("season_no").cloned().unwrap_or(Value::Null),
              rec.get("episode_from").cloned().unwrap_or(Value::Null),
              rec.get("episode_to").cloned().unwrap_or(Value::Null), json!(source),
              json!(note), json!(status)],
        );
        inserted += 1;
        clear_sync_ignored(ctx, &title, rec.get("season_no").unwrap_or(&Value::Null));
    }
    json!({"ok": true, "inserted": inserted, "skipped": skipped,
           "learned": learned, "pending": pending})
}

fn clean_watched_list(ctx: &ImportCtx, args: &[Value]) -> Value {
    let dry_run = bool_arg(args, 0);
    let rows = magic_db::rows(
        &ctx.db_path,
        "SELECT id, title, title_cn, match_by FROM watched_list", &[],
    ).unwrap_or_default();
    let mut updated = 0i64;
    let mut deleted = 0i64;
    let mut unchanged = 0i64;
    let mut samples = Vec::new();

    for item in &rows {
        let original = sval(item.get("title"));
        let clean = magic_core::clean_watched_title(Some(&original));
        let rid = ival(item.get("id"));
        if clean.is_empty() || junk_title(&clean) {
            if !dry_run {
                let _ = magic_db::execute(
                    &ctx.db_path, "DELETE FROM watched_list WHERE id = ?", &[json!(rid)],
                );
            }
            deleted += 1;
            if samples.len() < 12 {
                samples.push(json!({"action": "delete", "before": original}));
            }
            continue;
        }
        if clean == original {
            unchanged += 1;
            continue;
        }
        let title_cn = sval(item.get("title_cn"));
        let mut match_by = sval(item.get("match_by"));
        if match_by.is_empty() { match_by = "none".to_string(); }
        let (new_cn, new_match) = if match_by == "user" || (!title_cn.is_empty() && title_cn != original) {
            (if title_cn.is_empty() { Value::Null } else { Value::String(title_cn) }, match_by)
        } else {
            let m = if match_by == "none" || match_by == "native" { "native" } else { &match_by };
            (Value::String(clean.clone()), m.to_string())
        };
        if !dry_run {
            let _ = magic_db::execute(
                &ctx.db_path,
                "UPDATE watched_list SET title = ?, title_cn = ?, match_by = ? WHERE id = ?",
                &[json!(clean), new_cn, json!(new_match), json!(rid)],
            );
        }
        updated += 1;
        if samples.len() < 12 {
            samples.push(json!({"action": "update", "before": original, "after": clean}));
        }
    }
    json!({"ok": true, "dry_run": dry_run, "scanned": rows.len(),
           "updated": updated, "deleted": deleted, "unchanged": unchanged,
           "samples": samples})
}

fn commit_import(ctx: &ImportCtx, args: &[Value]) -> Value {
    let records = arg(args, 0).as_array().cloned().unwrap_or_default();
    let skip = bool_arg(args, 1);
    commit_records(ctx, &records, "manual", skip)
}

fn commit_import_list(ctx: &ImportCtx, args: &[Value]) -> Value {
    let records = arg(args, 0).as_array().cloned().unwrap_or_default();
    let skip = bool_arg(args, 1);

    let rows = magic_db::rows(
        &ctx.db_path,
        "SELECT id, title, title_cn, match_by, season_no, episode_from, episode_to FROM watched_list",
        &[],
    ).unwrap_or_default();
    let mut local: HashMap<(String, i64), Value> = HashMap::new();
    for r in rows {
        let key = (sval(r.get("title")).to_lowercase(), ival(r.get("season_no")));
        let ep_to = ival(r.get("episode_to"));
        let slot = local.entry(key).or_insert_with(|| json!({
            "row_id": ival(r.get("id")),
            "title": sval(r.get("title")),
            "title_cn": sval(r.get("title_cn")),
            "season_no": r.get("season_no").cloned().unwrap_or(Value::Null),
            "ep_to": ep_to,
            "user_edited": sval(r.get("match_by")) == "user",
        }));
        if ep_to > ival(slot.get("ep_to")) {
            slot["row_id"] = json!(ival(r.get("id")));
            slot["ep_to"] = json!(ep_to);
        }
        if sval(r.get("match_by")) == "user" {
            slot["user_edited"] = json!(true);
        }
        if sval(slot.get("title_cn")).is_empty() && !sval(r.get("title_cn")).is_empty() {
            slot["title_cn"] = json!(sval(r.get("title_cn")));
        }
    }

    let mut to_insert = Vec::new();
    let mut updated = 0i64;
    let mut skipped = 0i64;
    let stamp = magic_db::now();
    for rec in &records {
        let key = (sval(rec.get("title")).to_lowercase(), ival(rec.get("season_no")));
        let ep_to = ival(rec.get("episode_to"));
        let loc = match local.get_mut(&key) {
            Some(v) => v,
            None => { to_insert.push(rec.clone()); continue; }
        };
        if ep_to > ival(loc.get("ep_to")) {
            let _ = magic_db::execute(
                &ctx.db_path,
                "UPDATE watched_list SET episode_to = ?, episode_from = COALESCE(episode_from, 1), \
                 imported_at = ? WHERE id = ?",
                &[json!(ep_to), json!(stamp.clone()), loc.get("row_id").cloned().unwrap_or(Value::Null)],
            );
            loc["ep_to"] = json!(ep_to);
            updated += 1;
        } else {
            skipped += 1;
        }
        let rec_cn = sval(rec.get("title_cn"));
        if sval(loc.get("title_cn")).is_empty()
            && !loc.get("user_edited").and_then(|v| v.as_bool()).unwrap_or(false)
            && !rec_cn.is_empty()
            && rec_cn != sval(rec.get("title"))
        {
            let _ = magic_db::execute(
                &ctx.db_path, "UPDATE watched_list SET title_cn = ? WHERE id = ?",
                &[json!(rec_cn), loc.get("row_id").cloned().unwrap_or(Value::Null)],
            );
            loc["title_cn"] = json!(rec_cn);
        }
    }

    let mut out = if to_insert.is_empty() {
        json!({"ok": true, "inserted": 0, "skipped": 0, "learned": 0, "pending": 0})
    } else {
        commit_records(ctx, &to_insert, "listimport", skip)
    };
    out["updated"] = json!(updated);
    out["skipped"] = json!(ival(out.get("skipped")) + skipped);
    out
}

fn read_import_file(args: &[Value]) -> Value {
    let raw = str_arg(args, 0);
    let target = expand_user(Path::new(raw.trim().trim_matches('"')));
    if !target.exists() || !target.is_file() {
        return json!({"ok": false, "error": format!("文件不存在：{}", target.display())});
    }
    let size = match std::fs::metadata(&target) {
        Ok(m) => m.len(),
        Err(e) => return json!({"ok": false, "error": format!("OSError: {e}")}),
    };
    if size > 20 * 1024 * 1024 {
        return json!({"ok": false,
                      "error": format!("文件太大（{} MB），请只导入清单本身", size / 1024 / 1024)});
    }
    let bytes = match std::fs::read(&target) {
        Ok(b) => b,
        Err(e) => return json!({"ok": false, "error": format!("OSError: {e}")}),
    };
    let filename = target.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
    json!({
        "ok": true,
        "filename": filename,
        "path": target.to_string_lossy(),
        "format": magic_io::detect_format(&filename, ""),
        // Python Path.read_text() 走 universal newlines：CRLF / CR 都归一成 LF。
        "content": String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n"),
    })
}

fn dictionary_status(ctx: &ImportCtx, args: &[Value]) -> Value {
    let _ = args;
    // 四个 COUNT 合并成一次查询；旧实现每次开 4 次连接，切扫描页要几十毫秒。
    let counts = magic_db::row(&ctx.db_path, concat!(
        "SELECT ",
        "(SELECT COUNT(*) FROM name_alias) AS alias_total, ",
        "(SELECT COUNT(*) FROM name_alias WHERE source='builtin') AS builtin, ",
        "(SELECT COUNT(*) FROM media_files WHERE title_cn IS NULL ",
        " AND COALESCE(title_guess, title_raw) IS NOT NULL) AS unmatched_media, ",
        "(SELECT COUNT(*) FROM watched_list WHERE title_cn IS NULL OR title_cn='') AS unmatched_watched"
    ), &[]).ok().flatten().unwrap_or_default();
    let c = |k: &str| counts.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    let alias_total = c("alias_total");
    let builtin = c("builtin");
    let unmatched_media = c("unmatched_media");
    let unmatched_watched = c("unmatched_watched");
    static BUILTIN_COUNT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let builtin_terms = *BUILTIN_COUNT.get_or_init(|| builtin_items(ctx).len());
    let mode = magic_db::get_setting(
        &ctx.db_path, "metadata_source", Some(&json!("cache_first")), &HashMap::new(),
    ).ok().flatten().unwrap_or_else(|| "cache_first".to_string());
    json!({
        "builtin_terms": builtin_terms,
        "alias_total": alias_total,
        "builtin": builtin,
        "learned": alias_total - builtin,
        "unmatched": unmatched_media + unmatched_watched,
        "unmatched_media": unmatched_media,
        "unmatched_watched": unmatched_watched,
        // 进程内熔断状态尚未迁到 Rust；mode=local_only 时确定不可用。
        "online_available": mode != "local_only",
        "online_error": "",
        "mode": mode,
        "paused_sec": 0,
        "scrape_cache": magic_service::scrape_cache_stats(&ctx.db_path, &magic_db::now()),
    })
}

/// 返回 Some 表示该方法由本模块接管。
pub fn dispatch(ctx: &ImportCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    let value = match name {
        "clean_watched_list" => clean_watched_list(ctx, args),
        "commit_import" => commit_import(ctx, args),
        "commit_import_list" => commit_import_list(ctx, args),
        "read_import_file" => read_import_file(args),
        "dictionary_status" => dictionary_status(ctx, args),
        _ => return None,
    };
    Some((true, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_title_rules() {
        for s in ["", "- 完", "～完。", "——完", " 完 ", "、,，完。·"] {
            assert!(junk_title(s), "{s}");
        }
        for s in ["葬送的芙莉莲", "完结篇", " Completo "] {
            assert!(!junk_title(s), "{s}");
        }
    }

    #[test]
    fn bool_and_value_coercion() {
        assert!(bool_arg(&[json!("on")], 0));
        assert!(bool_arg(&[json!(1)], 0));
        assert!(!bool_arg(&[json!("false")], 0));
        assert_eq!(ival(Some(&json!(" 3 "))), 3);
        assert_eq!(ival(Some(&json!("abc"))), 0);
        assert_eq!(sval(Some(&json!(7))), "7");
    }

    #[test]
    fn dispatch_unknown() {
        let ctx = ImportCtx { db_path: "unused.db".into(), resource_dir: PathBuf::from(".") };
        assert!(dispatch(&ctx, "no_such_method", &[]).is_none());
    }
}
