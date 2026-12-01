//! Api 文件/目录/备份方法（任务 57 续）：重定位 / 目录增删 / JSON 全量备份。
//! 全部 DB + 临时目录可 parity；在线扫描（scan_now）不在此模块。

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const TABLES: &[&str] = &[
    "settings", "directories", "subjects", "media_files", "watched_list",
    "watchlist", "watch_progress", "watch_sessions", "name_alias", "work_meta",
];
const BACKUP_PREFIX: &str = "magicvideo-backup-";
const BACKUP_SUFFIX: &str = ".json";

pub struct IoCtx {
    pub db_path: String,
    pub data_dir: PathBuf,
}

impl IoCtx {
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

fn strip_quotes(text: &str) -> String {
    text.trim().trim_matches('"').to_string()
}

/// Python `_under_prefix`：Windows 路径大小写不敏感，`/` 归一成 `\`。
fn under_prefix(path: &str, prefix: &str) -> bool {
    let p = path.replace('/', "\\").to_lowercase();
    let pre = prefix.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    if pre.is_empty() {
        return false;
    }
    p == pre || p.starts_with(&format!("{pre}\\"))
}

// ---------------------------------------------------------------------------
// 目录增删
// ---------------------------------------------------------------------------
fn add_directory(ctx: &IoCtx, args: &[Value]) -> Value {
    let path = strip_quotes(&args.get(0).map(|v| py_str(Some(v))).unwrap_or_default());
    if path.is_empty() || !Path::new(&path).is_dir() {
        return json!({"ok": false, "error": format!("目录不存在：{path}")});
    }
    match magic_db::scalar(
        &ctx.db_path,
        "INSERT INTO directories(path) VALUES (?) ON CONFLICT(path) DO UPDATE SET enabled = 1 RETURNING id",
        &[json!(path)],
    ) {
        Ok(v) => json!({"ok": true, "id": v, "path": path}),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn remove_directory(ctx: &IoCtx, args: &[Value]) -> Value {
    let id = int_or(args.get(0), 0);
    let _ = magic_db::execute(&ctx.db_path, "DELETE FROM directories WHERE id = ?", &[json!(id)]);
    json!({"ok": true})
}

// ---------------------------------------------------------------------------
// 重定位：preview / apply（只读预览 + 单写事务）
// ---------------------------------------------------------------------------
fn relocate_items(ctx: &IoCtx, old: &str, new: &str) -> Vec<Value> {
    let existing: HashSet<String> = magic_db::rows(&ctx.db_path, "SELECT path FROM media_files", &[])
        .unwrap_or_default()
        .iter()
        .map(|r| py_str(r.get("path")))
        .collect();
    let base = new.trim_end_matches(|c| c == '\\' || c == '/');
    let mut items = Vec::new();
    for row in magic_db::rows(
        &ctx.db_path,
        "SELECT id, path, filename, missing_since FROM media_files",
        &[],
    )
    .unwrap_or_default()
    {
        let path = py_str(row.get("path"));
        if !under_prefix(&path, old) {
            continue;
        }
        let rel = path[old.trim_end_matches(|c| c == '\\' || c == '/').len()..]
            .trim_start_matches(|c| c == '\\' || c == '/');
        let target = Path::new(base).join(rel).to_string_lossy().to_string();
        items.push(json!({
            "id": row.get("id").cloned().unwrap_or(Value::Null),
            "old_path": path,
            "new_path": target,
            "filename": py_str(row.get("filename")),
            "was_missing": !py_str(row.get("missing_since")).is_empty(),
            "conflict": existing.contains(&target) && target != path,
            "target_exists": Path::new(&target).exists(),
        }));
    }
    items
}

fn relocate_validate(args: &[Value]) -> Result<(String, String), Value> {
    let old = strip_quotes(&args.get(0).map(|v| py_str(Some(v))).unwrap_or_default());
    let new = strip_quotes(&args.get(1).map(|v| py_str(Some(v))).unwrap_or_default());
    if old.is_empty() || new.is_empty() {
        return Err(json!({"ok": false, "error": "新旧路径前缀都不能为空"}));
    }
    let norm = |s: &str| s.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    if norm(&old) == norm(&new) {
        return Err(json!({"ok": false, "error": "新旧路径前缀相同，无需重定位"}));
    }
    Ok((old, new))
}

fn preview_relocate(ctx: &IoCtx, args: &[Value]) -> Value {
    let (old, new) = match relocate_validate(args) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let items = relocate_items(ctx, &old, &new);
    let conflicts = items.iter().filter(|i| i["conflict"].as_bool().unwrap_or(false)).count();
    let restorable = items
        .iter()
        .filter(|i| i["target_exists"].as_bool().unwrap_or(false) && !i["conflict"].as_bool().unwrap_or(false))
        .count();
    json!({
        "ok": true,
        "old_prefix": old,
        "new_prefix": new,
        "new_prefix_exists": Path::new(&new).is_dir(),
        "affected": items.len(),
        "conflicts": conflicts,
        "restorable": restorable,
        "samples": &items[..items.len().min(10)],
        "items": items,
    })
}

fn apply_relocate(ctx: &IoCtx, args: &[Value]) -> Value {
    let (old, new) = match relocate_validate(args) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let items = relocate_items(ctx, &old, &new);
    if items.is_empty() {
        return json!({"ok": true, "moved": 0, "conflicts": 0, "kept_missing": 0, "new_prefix": new});
    }
    let mut dir_id = Value::Null;
    if Path::new(&new).is_dir() {
        for row in magic_db::rows(&ctx.db_path, "SELECT id, path FROM directories", &[]).unwrap_or_default() {
            if under_prefix(&new, &py_str(row.get("path"))) {
                dir_id = row.get("id").cloned().unwrap_or(Value::Null);
                break;
            }
        }
        if dir_id.is_null() {
            let r = add_directory(ctx, &[json!(new)]);
            dir_id = r.get("id").cloned().unwrap_or(Value::Null);
        }
    }
    let stamp = magic_db::now();
    let mut statements: Vec<(String, Vec<Value>)> = Vec::new();
    let mut moved = 0i64;
    let mut conflicts = 0i64;
    let mut kept_missing = 0i64;
    for item in &items {
        if item["conflict"].as_bool().unwrap_or(false) {
            conflicts += 1;
            continue;
        }
        let target = py_str(item.get("new_path"));
        let target_exists = Path::new(&target).exists();
        let clear = if target_exists { "missing_since = NULL" } else { "missing_since = missing_since" };
        if !target_exists {
            kept_missing += 1;
        }
        let filename = Path::new(&target)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        statements.push((
            format!(
                "UPDATE media_files SET path = ?, filename = ?, dir_id = COALESCE(?, dir_id), \
                 {clear}, updated_at = ? WHERE id = ?"
            ),
            vec![json!(target), json!(filename), dir_id.clone(), json!(stamp), item["id"].clone()],
        ));
        moved += 1;
    }
    if !statements.is_empty() {
        if let Err(e) = magic_db::transaction_immediate(&ctx.db_path, &statements) {
            return json!({"ok": false, "error": e});
        }
    }
    json!({
        "ok": true,
        "moved": moved,
        "conflicts": conflicts,
        "kept_missing": kept_missing,
        "dir_id": dir_id,
        "new_prefix": new,
    })
}

// ---------------------------------------------------------------------------
// JSON 全量备份（10 表）
// ---------------------------------------------------------------------------
fn backup_dir(ctx: &IoCtx) -> PathBuf {
    ctx.data_dir.join("backups")
}

fn default_backup_path(ctx: &IoCtx) -> PathBuf {
    let directory = backup_dir(ctx);
    let _ = std::fs::create_dir_all(&directory);
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut path = directory.join(format!("{BACKUP_PREFIX}{stamp}{BACKUP_SUFFIX}"));
    let mut index = 2;
    while path.exists() {
        path = directory.join(format!("{BACKUP_PREFIX}{stamp}-{index}{BACKUP_SUFFIX}"));
        index += 1;
    }
    path
}

fn export_backup(ctx: &IoCtx, args: &[Value]) -> Value {
    let sqls: Vec<String> = TABLES.iter().map(|t| format!("SELECT * FROM {t}")).collect();
    let snapshots = match magic_db::snapshot_rows(&ctx.db_path, &sqls) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": format!("Error: {e}")}),
    };
    let mut tables: HashMap<String, Value> = HashMap::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (table, rows) in TABLES.iter().zip(snapshots.into_iter()) {
        let values: Vec<Value> = rows
            .into_iter()
            .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
            .collect();
        counts.insert((*table).to_string(), values.len());
        tables.insert((*table).to_string(), Value::Array(values));
    }
    let total: usize = counts.values().sum();
    let payload = json!({
        "app": "magic-video",
        "format_version": 1,
        "exported_at": magic_db::now(),
        "counts": counts,
        "tables": tables,
    });
    let target = match args.get(0).and_then(|v| v.as_str()) {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => default_backup_path(ctx),
    };
    if let Some(parent) = target.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return json!({"ok": false, "error": format!("Error: {e}")});
        }
    }
    let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
    if let Err(e) = std::fs::write(&target, text) {
        return json!({"ok": false, "error": format!("Error: {e}")});
    }
    magic_db::checkpoint(&ctx.db_path, "TRUNCATE");
    json!({
        "ok": true,
        "path": target.to_string_lossy().to_string(),
        "counts": counts,
        "total": total,
    })
}

// ---------------------------------------------------------------------------
// import_backup(path, mode) —— 自动备份 + BEGIN IMMEDIATE 单事务恢复
// ---------------------------------------------------------------------------
fn import_backup(ctx: &IoCtx, args: &[Value]) -> Value {
    let mode = args.get(1).and_then(|v| v.as_str()).unwrap_or("merge");
    if mode != "merge" && mode != "overwrite" {
        return json!({"ok": false, "error": format!("不支持的恢复模式：{mode}（只支持 merge / overwrite）")});
    }
    let source = PathBuf::from(args.get(0).and_then(|v| v.as_str()).unwrap_or(""));
    let text = match std::fs::read_to_string(&source) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
            return json!({"ok": false, "error": format!("备份文件不存在：{}", source.display())}),
        Err(e) => return json!({"ok": false, "error": format!("Error: {e}")}),
    };
    let payload: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": format!("JsonDecodeError: {e}")}),
    };
    let Some(tables) = payload.get("tables").and_then(|v| v.as_object()) else {
        return json!({"ok": false, "error": "备份文件格式不正确：缺少 tables 字段"});
    };
    // 自动备份当前库；失败就不动数据。
    let auto = export_backup(ctx, &[]);
    if !auto["ok"].as_bool().unwrap_or(false) {
        return json!({"ok": false, "error": format!("自动备份失败，已取消恢复：{}", py_str(auto.get("error")))});
    }
    let auto_backup = py_str(auto.get("path"));

    let was_recording = magic_db::get_int(&ctx.db_path, "recording_enabled", 1, &HashMap::new())
        .unwrap_or(1);
    if was_recording != 0 {
        let _ = magic_db::execute(&ctx.db_path,
            "UPDATE settings SET value = ? WHERE key = 'recording_enabled'", &[json!("0")]);
    }
    let mut statements: Vec<(String, Vec<Value>)> = Vec::new();
    // overwrite：反序清空 10 表（含 settings / directories）
    for table in TABLES.iter().rev() {
        if mode == "overwrite" {
            statements.push((format!("DELETE FROM {table}"), Vec::new()));
        }
    }
    // 记录每张表的 INSERT 语句区间 + 备份中的行数，用于算 inserted/skipped
    let mut ranges: Vec<(String, usize, usize, usize)> = Vec::new(); // table, start, end, rows
    for table in TABLES {
        let columns = magic_db::table_columns(&ctx.db_path, table).unwrap_or_default();
        let (used, values) = magic_io::normalize_rows(tables.get(*table), &columns);
        let start = statements.len();
        if !used.is_empty() && !values.is_empty() {
            let marks = vec!["?"; used.len()].join(",");
            let prefix = if mode == "merge" { "INSERT OR IGNORE" } else { "INSERT" };
            for row in &values {
                statements.push((format!("{prefix} INTO {table}({}) VALUES ({})", used.join(","), marks), row.clone()));
            }
        }
        ranges.push(((*table).to_string(), start, statements.len(), values.len()));
    }
    // connect() 已统一设置 busy_timeout（无需在事务内重复 PRAGMA）。
    let tx_result = magic_db::transaction_changes(&ctx.db_path, &statements);
    if was_recording != 0 {
        let _ = magic_db::execute(&ctx.db_path,
            "UPDATE settings SET value = ? WHERE key = 'recording_enabled'", &[json!("1")]);
    }
    let changes = match tx_result {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let mut inserted: HashMap<String, i64> = HashMap::new();
    let mut skipped: HashMap<String, i64> = HashMap::new();
    for (table, start, end, rows) in ranges {
        let written: i64 = if end > start { changes[start..end].iter().sum() } else { 0 };
        inserted.insert(table.clone(), written);
        skipped.insert(table, rows as i64 - written);
    }
    json!({
        "ok": true,
        "mode": mode,
        "inserted": inserted,
        "skipped": skipped,
        "auto_backup": auto_backup,
    })
}

// ---------------------------------------------------------------------------
pub fn dispatch(ctx: &IoCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    let result: Result<Value, String> = match name {
        "add_directory" => Ok(add_directory(ctx, args)),
        "remove_directory" => Ok(remove_directory(ctx, args)),
        "preview_relocate" => Ok(preview_relocate(ctx, args)),
        "apply_relocate" => Ok(apply_relocate(ctx, args)),
        "export_backup" => Ok(export_backup(ctx, args)),
        "import_backup" => Ok(import_backup(ctx, args)),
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
    fn under_prefix_windows_semantics() {
        assert!(under_prefix(r"D:\videos\a.mkv", "d:/videos"));
        assert!(under_prefix(r"D:\videos", r"D:\videos\\"));
        assert!(!under_prefix(r"D:\videos2\a.mkv", r"D:\videos"));
        assert!(!under_prefix("anything", ""));
    }

    #[test]
    fn dispatch_unknown() {
        let ctx = IoCtx::new(&PathBuf::from("D:/nonexistent"));
        assert!(dispatch(&ctx, "no_such_method", &[]).is_none());
    }
}
