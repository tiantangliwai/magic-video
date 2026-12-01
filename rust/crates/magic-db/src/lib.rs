//! Magic Video SQLite 数据层底座（阶段 4）。
//! 复刻 app/db.py 的连接 PRAGMA / busy 重试 / 幂等建表迁移 / 通用 SQL 原语 / 设置读写。
//! 只操作调用方传入的库路径；本 crate 绝不猜真实库路径。

mod schema;

use chrono::Local;
use rusqlite::types::{Value as SqlValue};
use rusqlite::{params_from_iter, Connection};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread::sleep;
use std::time::Duration;

pub use schema::{MIGRATIONS, SCHEMA};

static WAL_READY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static INITIALIZED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static WRITE_COUNT: AtomicUsize = AtomicUsize::new(0);

const BUSY_HINTS: &[&str] = &["locked", "busy", "readonly"];
const RETRY_DELAYS_MS: &[u64] = &[50, 120, 300, 600];

#[cfg(feature = "python")]
mod python;

pub fn now() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 测试/parity 用：清空进程内 WAL / 初始化 / 写次数状态。
pub fn reset_state() {
    if let Ok(mut wal) = WAL_READY.lock() { wal.clear(); }
    if let Ok(mut init) = INITIALIZED.lock() { init.clear(); }
    WRITE_COUNT.store(0, Ordering::SeqCst);
}

pub fn is_busy_message(message: &str) -> bool {
    let low = message.to_lowercase();
    BUSY_HINTS.iter().any(|hint| low.contains(hint))
}

fn is_busy_error(err: &str) -> bool { is_busy_message(err) }

fn retry<T, F>(mut action: F) -> Result<T, String>
where
    F: FnMut() -> Result<T, String>,
{
    let tries = RETRY_DELAYS_MS.len() + 1;
    for attempt in 0..tries {
        match action() {
            Ok(v) => return Ok(v),
            Err(err) if attempt + 1 < tries && is_busy_error(&err) => {
                sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt]));
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!("retry loop must return")
}

fn path_key(path: &str) -> String {
    let candidate = Path::new(path);
    candidate
        .canonicalize()
        .unwrap_or_else(|_| candidate.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn ensure_parent(path: &str) -> Result<(), String> {
    let candidate = Path::new(path);
    if let Some(parent) = candidate.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn connect(path: &str) -> Result<Connection, String> {
    ensure_parent(path)?;
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    // 顺序与 Python 一致：busy_timeout 必须先于 journal_mode。
    conn.busy_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;

    let key = path_key(path);
    let already = WAL_READY.lock().ok().map(|g| g.contains(&key)).unwrap_or(false);
    if !already {
        // 读一次再决定，缩小多进程冷启动抢 -shm 的窗口；失败不记账，交给外层重试。
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap_or_default();
        if mode.to_lowercase() != "wal" {
            // WAL 首次切换可能被另一个进程抢锁；Python 侧同样吞掉这种 OperationalError。
            let _ = conn.execute_batch("PRAGMA journal_mode=WAL");
        }
        if let Ok(mut guard) = WAL_READY.lock() {
            guard.insert(key);
        }
    }
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

fn to_sql(value: &Value) -> Result<SqlValue, String> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::Bool(b) => Ok(SqlValue::Integer(if *b { 1 } else { 0 })),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(SqlValue::Integer(i))
            } else if let Some(f) = n.as_f64() {
                Ok(SqlValue::Real(f))
            } else {
                Err("number out of sqlite range".to_string())
            }
        }
        Value::String(s) => Ok(SqlValue::Text(s.clone())),
        Value::Array(_) | Value::Object(_) => {
            Err("sqlite parameter only accepts null/bool/number/string".to_string())
        }
    }
}

fn sql_params(params: &[Value]) -> Result<Vec<SqlValue>, String> {
    params.iter().map(to_sql).collect()
}

fn from_sql(value: SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => Value::Number(i.into()),
        SqlValue::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        SqlValue::Text(s) => Value::String(s),
        SqlValue::Blob(b) => Value::Array(b.into_iter().map(|x| Value::Number(x.into())).collect()),
    }
}

fn migrate(conn: &Connection) -> Result<(), String> {
    for (table, columns) in MIGRATIONS {
        let existing: HashSet<String> = {
            let sql = format!("PRAGMA table_info({})", table);
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let names = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| e.to_string())?;
            let mut set = HashSet::new();
            for name in names {
                set.insert(name.map_err(|e| e.to_string())?);
            }
            set
        };
        for (name, declaration) in *columns {
            if existing.contains(*name) {
                continue;
            }
            let sql = format!("ALTER TABLE {} ADD COLUMN {} {}", table, name, declaration);
            conn.execute(&sql, []).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn create_schema(path: &str, defaults: &HashMap<String, String>) -> Result<(), String> {
    let conn = connect(path)?;
    // executescript 会先提交挂起事务；CREATE IF NOT EXISTS 本身幂等。
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let outcome = (|| -> Result<(), String> {
        migrate(&conn)?;
        let mut stmt = conn
            .prepare("INSERT OR IGNORE INTO settings(key, value) VALUES (?, ?)")
            .map_err(|e| e.to_string())?;
        for (key, value) in defaults {
            stmt.execute(rusqlite::params![key, value])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    match outcome {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

pub fn init_db(path: &str, defaults: &HashMap<String, String>) -> Result<(), String> {
    let key = path_key(path);
    if INITIALIZED.lock().ok().map(|g| g.contains(&key)).unwrap_or(false) {
        return Ok(());
    }
    retry(|| create_schema(path, defaults))?;
    if let Ok(mut guard) = INITIALIZED.lock() {
        guard.insert(key);
    }
    Ok(())
}

pub fn rows(path: &str, sql: &str, params: &[Value]) -> Result<Vec<HashMap<String, Value>>, String> {
    retry(|| {
        let conn = connect(path)?;
        let params = sql_params(params)?;
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mapped = stmt
            .query_map(params_from_iter(params.iter()), |r| {
                let mut row = HashMap::new();
                for (i, name) in columns.iter().enumerate() {
                    let value: SqlValue = r.get(i)?;
                    row.insert(name.clone(), from_sql(value));
                }
                Ok(row)
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for item in mapped {
            out.push(item.map_err(|e| e.to_string())?);
        }
        Ok(out)
    })
}

pub fn row(path: &str, sql: &str, params: &[Value]) -> Result<Option<HashMap<String, Value>>, String> {
    Ok(rows(path, sql, params)?.into_iter().next())
}

/// 单连接显式读事务里顺序执行多条 SELECT（对齐 backup.export_to_json 的
/// `conn.execute("BEGIN")` → 10 表 SELECT → `COMMIT`），保证所有表读同一 WAL 快照。
pub fn snapshot_rows(
    path: &str,
    sqls: &[String],
) -> Result<Vec<Vec<HashMap<String, Value>>>, String> {
    retry(|| {
        let conn = connect(path)?;
        conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
        let mut all = Vec::new();
        for sql in sqls {
            let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
            let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
            let mapped = stmt
                .query_map([], |r| {
                    let mut row = HashMap::new();
                    for (i, name) in columns.iter().enumerate() {
                        let value: SqlValue = r.get(i)?;
                        row.insert(name.clone(), from_sql(value));
                    }
                    Ok(row)
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for item in mapped {
                out.push(item.map_err(|e| e.to_string())?);
            }
            all.push(out);
        }
        conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
        Ok(all)
    })
}

pub fn scalar(path: &str, sql: &str, params: &[Value]) -> Result<Value, String> {
    retry(|| {
        let conn = connect(path)?;
        let params = sql_params(params)?;
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let mut mapped = stmt
            .query_map(params_from_iter(params.iter()), |r| {
                let value: SqlValue = r.get(0)?;
                Ok(from_sql(value))
            })
            .map_err(|e| e.to_string())?;
        match mapped.next() {
            Some(v) => v.map_err(|e| e.to_string()),
            None => Ok(Value::Null),
        }
    })
}

pub fn execute(path: &str, sql: &str, params: &[Value]) -> Result<i64, String> {
    let result = retry(|| {
        let conn = connect(path)?;
        let params = sql_params(params)?;
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let changes = stmt
            .execute(params_from_iter(params.iter()))
            .map_err(|e| e.to_string())?;
        let last = conn.last_insert_rowid();
        Ok(if last != 0 { last } else { changes as i64 })
    })?;
    WRITE_COUNT.fetch_add(1, Ordering::SeqCst);
    Ok(result)
}

/// 在一个 BEGIN IMMEDIATE 事务里顺序执行多条语句（对齐 Python db.session(immediate=True)）。
/// 这是守护写进度防 SQLITE_BUSY_SNAPSHOT 的关键：先拿写锁再读再写，避免快照失效。
/// statements: Vec<(sql, params)>；返回每条语句的 changes 之和。
pub fn transaction_immediate(path: &str, statements: &[(String, Vec<Value>)]) -> Result<i64, String> {
    let result = retry(|| {
        let mut conn = connect(path)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let mut total = 0i64;
        for (sql, params) in statements {
            let p = sql_params(params)?;
            total += tx
                .prepare(sql)
                .and_then(|mut stmt| stmt.execute(params_from_iter(p.iter())))
                .map_err(|e| e.to_string())? as i64;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(total)
    })?;
    WRITE_COUNT.fetch_add(1, Ordering::SeqCst);
    Ok(result)
}

/// 与 transaction_immediate 相同，但返回每条语句各自的 `changes()` 数。
/// 对齐 Python `conn.total_changes` 差值：INSERT OR IGNORE 时跳过冲突行不算写入。
pub fn transaction_changes(
    path: &str,
    statements: &[(String, Vec<Value>)],
) -> Result<Vec<i64>, String> {
    retry(|| {
        let mut conn = connect(path)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let mut per = Vec::new();
        for (sql, params) in statements {
            let p = sql_params(params)?;
            let affected = tx.prepare(sql)
                .and_then(|mut stmt| stmt.execute(params_from_iter(p.iter())))
                .map_err(|e| e.to_string())? as i64;
            per.push(affected);
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(per)
    })
}

pub fn executemany(path: &str, sql: &str, payload: &[Vec<Value>]) -> Result<i64, String> {
    let result = retry(|| {
        let conn = connect(path)?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let mut total = 0i64;
        {
            let mut stmt = tx.prepare(sql).map_err(|e| e.to_string())?;
            for item in payload {
                let params = sql_params(item)?;
                total += stmt
                    .execute(params_from_iter(params.iter()))
                    .map_err(|e| e.to_string())? as i64;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(total)
    })?;
    WRITE_COUNT.fetch_add(1, Ordering::SeqCst);
    Ok(result)
}

pub fn write_count() -> usize { WRITE_COUNT.load(Ordering::SeqCst) }

fn json_string(value: Option<&Value>) -> Option<String> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Bool(b)) => Some(if *b { "True".to_string() } else { "False".to_string() }),
        Some(v) => Some(v.to_string()),
    }
}

pub fn get_setting(
    path: &str,
    key: &str,
    default: Option<&Value>,
    defaults: &HashMap<String, String>,
) -> Result<Option<String>, String> {
    if let Some(found) = row(path, "SELECT value FROM settings WHERE key = ?", &[Value::String(key.to_string())])? {
        if let Some(value) = found.get("value") {
            return Ok(Some(json_string(Some(value)).unwrap_or_default()));
        }
    }
    if let Some(d) = default {
        if !d.is_null() {
            return Ok(Some(json_string(Some(d)).unwrap_or_default()));
        }
    }
    Ok(defaults.get(key).cloned())
}

pub fn get_int(
    path: &str,
    key: &str,
    default: i64,
    defaults: &HashMap<String, String>,
) -> Result<i64, String> {
    let value = get_setting(path, key, Some(&Value::Number(default.into())), defaults)?;
    match value.and_then(|s| s.trim().parse::<f64>().ok()) {
        Some(f) => Ok(f as i64),
        None => Ok(default),
    }
}

pub fn set_setting(path: &str, key: &str, value: &str) -> Result<(), String> {
    execute(
        path,
        "INSERT INTO settings(key, value, updated_at) VALUES (?, ?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        &[Value::String(key.to_string()), Value::String(value.to_string()), Value::String(now())],
    )
    .map(|_| ())
}

pub fn all_settings(path: &str, defaults: &HashMap<String, Value>) -> Result<HashMap<String, Value>, String> {
    // Python all_settings() 以 config.DEFAULTS 原始类型打底（int/str 混合），
    // 再由 settings 表的字符串值覆盖；这里保留原始 JSON 类型，避免假装全都是字符串。
    let mut merged = defaults.clone();
    for item in rows(path, "SELECT key, value FROM settings", &[])? {
        if let (Some(k), Some(v)) = (item.get("key"), item.get("value")) {
            merged.insert(json_string(Some(k)).unwrap_or_default(), v.clone());
        }
    }
    Ok(merged)
}

/// 表实际列名（对齐 backup._table_columns 的 PRAGMA table_info）。
pub fn table_columns(path: &str, table: &str) -> Result<Vec<String>, String> {
    let rows = rows(path, &format!("PRAGMA table_info({table})"), &[])?;
    Ok(rows
        .iter()
        .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(str::to_string))
        .collect())
}

pub fn checkpoint(path: &str, mode: &str) {
    let sql = format!("PRAGMA wal_checkpoint({})", mode);
    let _ = retry(|| {
        let conn = connect(path)?;
        conn.execute_batch(&sql).map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_contains_all_core_tables() {
        for table in ["settings", "media_files", "watchlist", "watch_progress", "watch_sessions", "work_meta"] {
            assert!(SCHEMA.contains(&format!("CREATE TABLE IF NOT EXISTS {} ", table)));
        }
    }

    #[test]
    fn migrations_only_add_columns() {
        for (_, columns) in MIGRATIONS {
            for (_, declaration) in *columns {
                assert!(!declaration.to_lowercase().contains("drop"));
                assert!(!declaration.to_lowercase().contains("delete"));
            }
        }
    }
}
