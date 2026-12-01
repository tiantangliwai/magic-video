//! Api 杂项方法（任务 57 下一批）：扫描诊断 / 软忽略缺失 / 备份列表 / 看过的目录。
//! 全部为 DB 读 + 轻量文件 IO，零 Python、零 GUI、零在线网络。

use chrono::{Local, TimeZone};
use magic_blacklist::build_state;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct MiscCtx {
    pub db_path: String,
    pub data_dir: PathBuf,
}

impl MiscCtx {
    pub fn new(data_dir: &PathBuf) -> Self {
        Self {
            db_path: data_dir.join("library.db").to_string_lossy().to_string(),
            data_dir: data_dir.clone(),
        }
    }
}

fn py_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => if *b { "True".to_string() } else { "False".to_string() },
        _ => String::new(),
    }
}

fn int_or(v: Option<&Value>, default: i64) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(default),
        _ => default,
    }
}

/// Python bool() 语义：非空字符串为 True（"0" 也是），数字 0/0.0 为 False。
fn py_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0 || n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    }
}

fn db_rows(path: &str, sql: &str, params: &[Value]) -> Vec<HashMap<String, Value>> {
    magic_db::rows(path, sql, params).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// dismiss_missing(file_ids) —— 软忽略「找不到文件」的条目，只写 deleted_at
// ---------------------------------------------------------------------------
fn dismiss_missing(ctx: &MiscCtx, args: &[Value]) -> Result<Value, String> {
    let ids: Vec<i64> = args
        .get(0)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    let text = match v {
                        Value::String(s) => s.trim().to_string(),
                        Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    };
                    // 对齐 Python: str(i).strip().isdigit() —— 负数/小数一律过滤
                    if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) {
                        text.parse::<i64>().ok()
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        return Ok(json!({"ok": false, "error": "没有选中任何文件"}));
    }
    let marks = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "UPDATE media_files SET deleted_at = COALESCE(deleted_at, ?) \
         WHERE missing_since IS NOT NULL AND id IN ({marks})"
    );
    let mut params = vec![json!(magic_db::now())];
    params.extend(ids.iter().map(|id| json!(id)));
    let affected = magic_db::execute(&ctx.db_path, &sql, &params)?;
    Ok(json!({"ok": true, "dismissed": affected}))
}

// ---------------------------------------------------------------------------
// diagnose_library() —— 只读体检：目录可达性 + 缺失文件统计
// ---------------------------------------------------------------------------
fn diagnose_library(ctx: &MiscCtx) -> Value {
    let mut directories = Vec::new();
    let mut total_missing = 0i64;
    for d in db_rows(&ctx.db_path, "SELECT * FROM directories ORDER BY id", &[]) {
        let path = py_str(d.get("path"));
        let reachable = Path::new(&path).is_dir();
        let stats = magic_db::row(
            &ctx.db_path,
            "SELECT COUNT(*) AS total, \
             SUM(CASE WHEN missing_since IS NOT NULL THEN 1 ELSE 0 END) AS missing \
             FROM media_files WHERE dir_id = ?",
            &[d.get("id").cloned().unwrap_or(Value::Null)],
        )
        .ok()
        .flatten()
        .unwrap_or_default();
        let total = int_or(stats.get("total"), 0);
        let missing = int_or(stats.get("missing"), 0);
        directories.push(json!({
            "id": d.get("id").cloned().unwrap_or(Value::Null),
            "path": path,
            "enabled": py_bool(d.get("enabled")),
            "reachable": reachable,
            "files": total,
            "missing": missing,
            "last_scan_at": d.get("last_scan_at").cloned().unwrap_or(Value::Null),
            "needs_scan": !reachable && total > 0 && missing < total,
        }));
        total_missing += missing;
    }
    let missing_ids: Vec<Value> = db_rows(
        &ctx.db_path,
        "SELECT id FROM media_files WHERE missing_since IS NOT NULL ORDER BY id LIMIT 500",
        &[],
    )
    .iter()
    .map(|r| r.get("id").cloned().unwrap_or(Value::Null))
    .collect();
    json!({
        "ok": true,
        "directories": directories,
        "total_missing": total_missing,
        "missing_ids": missing_ids,
    })
}

// ---------------------------------------------------------------------------
// list_backups() —— DATA_DIR/backups 下的 JSON 备份，按修改时间倒序
// ---------------------------------------------------------------------------
fn list_backups(ctx: &MiscCtx) -> Value {
    const PREFIX: &str = "magicvideo-backup-";
    const SUFFIX: &str = ".json";
    let directory = ctx.data_dir.join("backups");
    if !directory.is_dir() {
        return json!([]);
    }
    let mut files: Vec<(PathBuf, u64, u32)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&directory) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with(PREFIX) || !name.ends_with(SUFFIX) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            if !meta.is_file() {
                continue;
            }
            let modified = match meta.modified() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let dur = modified.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            files.push((entry.path(), dur.as_secs(), dur.subsec_nanos()));
        }
    }
    files.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    let result: Vec<Value> = files
        .into_iter()
        .map(|(path, secs, nanos)| {
            let dt = Local
                .timestamp_opt(secs as i64, nanos)
                .single()
                .unwrap_or_else(Local::now);
            json!({
                "path": path.to_string_lossy().to_string(),
                "name": path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                "size": std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                "mtime": dt.format("%Y-%m-%d %H:%M:%S").to_string(),
            })
        })
        .collect();
    json!(result)
}

// ---------------------------------------------------------------------------
// watched_folders() —— 看过的列表每行 -> 本地目录（只决定按钮是否出现）
// ---------------------------------------------------------------------------

/// 对齐 Api._existing_folder：发布目录若被移走，最多向上回退 2 层；
/// 向上回退不会退到扫描根，也不会跨出扫描根。
fn existing_folder(folder: &str, roots: &[String]) -> String {
    let exists = Path::new(folder).is_dir();
    let (safe, _) = magic_native::fileops::is_safe_directory(Some(folder), roots, exists);
    if safe {
        return folder.to_string();
    }
    let mut current = Path::new(folder).to_path_buf();
    let root_paths: Vec<PathBuf> = roots
        .iter()
        .filter(|r| !r.trim().is_empty())
        .map(|r| PathBuf::from(r))
        .collect();
    for _ in 0..2 {
        let parent = match current.parent() {
            Some(p) => p.to_path_buf(),
            None => return String::new(),
        };
        if parent == current {
            return String::new();
        }
        let resolved_parent = parent.canonicalize().unwrap_or_else(|_| parent.clone());
        let roots_resolved: Vec<PathBuf> = root_paths
            .iter()
            .map(|r| r.canonicalize().unwrap_or_else(|_| r.clone()))
            .collect();
        // 比较时才 resolve（Windows 可能给短名）；返回给调用方的始终是原始长路径
        if roots_resolved.iter().any(|r| *r == resolved_parent) {
            return String::new();
        }
        if !roots_resolved.iter().any(|r| resolved_parent.starts_with(r)) {
            return String::new();
        }
        let text = parent.to_string_lossy().to_string();
        let (safe, _) = magic_native::fileops::is_safe_directory(Some(&text), roots, parent.is_dir());
        if safe {
            return text;
        }
        current = parent;
    }
    String::new()
}

fn watched_folder_for(title: &str, title_cn: &str, media: &[magic_watchlist::MediaRow], roots: &[String]) -> String {
    // dict.fromkeys 保序去重：title/title_cn 相同只跑一轮全库匹配
    let mut titles: Vec<String> = Vec::new();
    for candidate in [title, title_cn] {
        let t = candidate.trim();
        if !t.is_empty() && !titles.iter().any(|x| x == t) {
            titles.push(t.to_string());
        }
    }
    for t in titles {
        let result = magic_watchlist::match_files(&t, media);
        if result.shown.is_empty() {
            continue;
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for file in &result.shown {
            let path = py_str(file.get("path"));
            if let Some(parent) = Path::new(&path).parent() {
                let folder = parent.to_string_lossy().to_string();
                if !folder.is_empty() {
                    *counts.entry(folder).or_insert(0) += 1;
                }
            }
        }
        let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        for (folder, _) in ranked {
            let existing = existing_folder(&folder, roots);
            if !existing.is_empty() {
                return existing;
            }
        }
    }
    String::new()
}

fn watched_folders(ctx: &MiscCtx) -> Value {
    let rows = db_rows(&ctx.db_path, "SELECT id, title, title_cn FROM watched_list", &[]);
    let empty_defaults = HashMap::new();
    let gs = |k: &str| -> String {
        magic_db::get_setting(&ctx.db_path, k, None, &empty_defaults)
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    let state = build_state(
        &gs("video_blacklist"),
        &gs("video_blacklist_paths"),
        &gs("blacklist_enabled"),
    );
    let media = magic_watchlist::media_haystacks(&ctx.db_path, &state, &empty_defaults).unwrap_or_default();
    let roots: Vec<String> = db_rows(&ctx.db_path, "SELECT path FROM directories", &[])
        .iter()
        .map(|r| py_str(r.get("path")))
        .collect();

    let mut folders = serde_json::Map::new();
    let mut by_title: HashMap<(String, String), String> = HashMap::new();
    for row in rows {
        let title = py_str(row.get("title"));
        let title_cn = py_str(row.get("title_cn"));
        let key = (title.trim().to_string(), title_cn.trim().to_string());
        let folder = by_title
            .entry(key)
            .or_insert_with(|| watched_folder_for(&title, &title_cn, &media, &roots))
            .clone();
        if !folder.is_empty() {
            folders.insert(int_or(row.get("id"), 0).to_string(), json!(folder));
        }
    }
    json!({"ok": true, "folders": folders})
}

// ---------------------------------------------------------------------------
// set_embed_player(enabled) —— 内嵌播放器开关（纯 DB 写）
// ---------------------------------------------------------------------------
fn set_embed_player(ctx: &MiscCtx, args: &[Value]) -> Value {
    let enabled = match args.get(0) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => matches!(s.as_str(), "1" | "true" | "on"),
        _ => false,
    };
    let wanted = if enabled { 1 } else { 0 };
    let _ = magic_db::set_setting(&ctx.db_path, "embed_player", &wanted.to_string());
    json!({"ok": true, "enabled": wanted != 0})
}

// ---------------------------------------------------------------------------
// player_adjacent(file_id, direction) —— 剧集树里求相邻集（纯逻辑）
// ---------------------------------------------------------------------------
fn collect_tree_files(node: &Value, out: &mut Vec<Value>) {
    if let Some(files) = node.get("files").and_then(|v| v.as_array()) {
        out.extend(files.iter().cloned());
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for child in children {
            collect_tree_files(child, out);
        }
    }
}

/// Python `a or b or c`：取第一个非空字符串，全空返回 Null。
fn first_nonempty<'a>(values: &[Option<&'a Value>]) -> Value {
    for v in values {
        if let Some(s) = v.and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return json!(s);
            }
        }
    }
    Value::Null
}

fn player_adjacent(ctx: &MiscCtx, args: &[Value]) -> Value {
    let fid = match args.get(0) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => match s.trim().parse::<i64>() {
            Ok(v) => v,
            Err(_) => return json!({"ok": false, "error": "文件 id 无效"}),
        },
        _ => return json!({"ok": false, "error": "文件 id 无效"}),
    };
    let step: i64 = if args.get(1).and_then(|v| v.as_str()) == Some("prev") { -1 } else { 1 };
    let dbctx = super::service_api::DbCtx::new(&ctx.data_dir);
    let tree = super::service_api::build_series_tree(&dbctx);
    let groups = tree.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for group in &groups {
        let mut files = Vec::new();
        collect_tree_files(group, &mut files);
        if !files.iter().any(|f| int_or(f.get("id"), 0) == fid) {
            continue;
        }
        let mut rows: Vec<(Value, magic_tree::Row)> = files
            .iter()
            .map(|f| (f.clone(), magic_tree::Row::from_json(f)))
            .collect();
        rows.sort_by(|a, b| magic_tree::file_order(&a.1).cmp(&magic_tree::file_order(&b.1)));
        let ids: Vec<i64> = rows.iter().map(|(v, _)| int_or(v.get("id"), 0)).collect();
        let pos = match ids.iter().position(|x| *x == fid) {
            Some(p) => p as i64,
            None => return json!({"ok": false, "error": "该文件不在剧集序列中"}),
        };
        let index = pos + step;
        if index < 0 {
            return json!({"ok": false, "error": "已经是第一集"});
        }
        if index >= ids.len() as i64 {
            return json!({"ok": false, "error": "已经是最后一集"});
        }
        let (target_v, target_row) = &rows[index as usize];
        let src = index - step;
        let src_pair = if src >= 0 && src < rows.len() as i64 { Some(&rows[src as usize]) } else { None };
        let title = first_nonempty(&[
            target_v.get("display_title"),
            target_v.get("title_guess"),
            target_v.get("filename"),
        ]);
        return json!({
            "ok": true,
            "file_id": ids[index as usize],
            "title": title,
            "direction": if step > 0 { "next" } else { "prev" },
            "index": index + 1,
            "total": ids.len(),
            "season": target_row.tree_season.map(|v| json!(v)).unwrap_or(Value::Null),
            "episode": target_row.tree_episode.map(|v| json!(v)).unwrap_or(Value::Null),
            "from_season": src_pair.and_then(|(_, r)| r.tree_season.map(|v| json!(v))).unwrap_or(Value::Null),
            "from_episode": src_pair.and_then(|(_, r)| r.tree_episode.map(|v| json!(v))).unwrap_or(Value::Null),
        });
    }
    json!({"ok": false, "error": "找不到该文件所属的剧集分组"})
}

// ---------------------------------------------------------------------------
// 文件/目录对话框（纯 GUI 副作用，错误文案对齐 Python Api）
// ---------------------------------------------------------------------------
#[cfg(windows)]
fn dialog_result(choice: magic_native::dialog::Choice) -> Value {
    if choice.cancelled {
        json!({"ok": false, "error": "已取消"})
    } else if !choice.error.is_empty() {
        json!({"ok": false, "error": choice.error})
    } else {
        json!({"ok": true, "path": choice.path})
    }
}

pub fn dispatch(ctx: &MiscCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    let result: Result<Value, String> = match name {
        "dismiss_missing" => dismiss_missing(ctx, args),
        "diagnose_library" => Ok(diagnose_library(ctx)),
        "list_backups" => Ok(list_backups(ctx)),
        "watched_folders" => Ok(watched_folders(ctx)),
        "set_embed_player" => Ok(set_embed_player(ctx, args)),
        "player_adjacent" => Ok(player_adjacent(ctx, args)),
        #[cfg(windows)]
        "choose_directory" => Ok(dialog_result(magic_native::dialog::choose_directory())),
        #[cfg(windows)]
        "choose_image_file" => Ok(dialog_result(magic_native::dialog::choose_image_file())),
        #[cfg(windows)]
        "choose_import_file" => Ok(dialog_result(magic_native::dialog::choose_import_file())),
        _ => return None,
    };
    match result {
        Ok(v) => {
            let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(true);
            Some((ok, v))
        }
        Err(e) => Some((false, json!({"ok": false, "error": e}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_bool_matches_python_truthiness() {
        assert!(py_bool(Some(&json!("0"))));   // bool("0") == True
        assert!(!py_bool(Some(&json!(""))));
        assert!(!py_bool(Some(&json!(0))));
        assert!(py_bool(Some(&json!(2))));
        assert!(!py_bool(None));
    }

    #[test]
    fn dismiss_filters_non_digits() {
        assert_eq!(dismiss_missing(&MiscCtx::new(&PathBuf::from("D:/nonexistent")), &[json!([])]).unwrap(),
                   json!({"ok": false, "error": "没有选中任何文件"}));
        assert_eq!(dismiss_missing(&MiscCtx::new(&PathBuf::from("D:/nonexistent")),
                                   &[json!(["-1", "1.5", "x"])]).unwrap(),
                   json!({"ok": false, "error": "没有选中任何文件"}));
    }

    #[test]
    fn dispatch_unknown() {
        let ctx = MiscCtx::new(&PathBuf::from("D:/nonexistent"));
        assert!(dispatch(&ctx, "no_such_method", &[]).is_none());
    }
}
