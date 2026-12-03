//! magic-service：app/api.py 中「可离线 parity 的 DB 读 + 纯逻辑」方法复刻。
//!
//! 第一批（watch-progress 只读簇）：get_versions / get_stats / get_history /
//! get_watch_stats / get_watch_calendar。逐条对齐 Python 行为，不碰 GUI / Win32 /
//! 外部进程 / 网络。blacklist state 与 now 日期由调用方注入，保证 CLI 与 .pyd 两通道
//! parity 时用同一份快照，不依赖进程当前时间。
//!
//! 铁律：所有 DB 读走 magic-db 原语，接收显式 db_path，可在隔离库 parity；
//! 只读，不改库；黑名单只隐藏行。

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration as StdDuration, Instant};

use magic_blacklist::State as BlacklistState;
use serde_json::{json, Map, Value};

#[cfg(feature = "python")]
pub mod python;

/// Python `db.rows()` 返回 dict → serde Value::Object（供 filter_rows / 聚合用）。
fn hashmap_to_value(m: HashMap<String, Value>) -> Value {
    let mut obj = Map::new();
    for (k, v) in m {
        obj.insert(k, v);
    }
    Value::Object(obj)
}

/// `db.rows` 包装：返回 Vec<Value>，每个元素是行对象。
fn query_rows(path: &str, sql: &str, params: &[Value]) -> Vec<Value> {
    magic_db::rows(path, sql, params)
        .unwrap_or_default()
        .into_iter()
        .map(hashmap_to_value)
        .collect()
}

fn query_row(path: &str, sql: &str, params: &[Value]) -> Option<Value> {
    magic_db::row(path, sql, params)
        .ok()
        .flatten()
        .map(hashmap_to_value)
}

/// 黑名单 SQL 粗筛的快路径。
///
/// 旧做法把 50 个词展开成 ~150 个 GLOB/LIKE 条件塞进每条 SQL，SQLite 要在 2000+
/// 行上逐条件求值，媒体库分页一次要 200ms。这里改为：按数据指纹 + 黑名单快照
/// 在 Rust 里算一次「该隐藏的 file_id」，之后查询只走 `id NOT IN (...)`（主键索引）。
/// 语义仍由 magic_blacklist::filter_rows 精筛保证，只隐藏行、不删行。
fn blacklist_clause(db_path: &str, alias: &str, state: &BlacklistState) -> (String, Vec<Value>) {
    if !state.active() {
        return (String::new(), Vec::new());
    }
    let fp = magic_db::row(db_path, concat!(
        "SELECT COUNT(*) AS n, COALESCE(MAX(id),0) AS max_id, ",
        "COALESCE(SUM(LENGTH(COALESCE(filename,'')) + LENGTH(COALESCE(title_guess,'')) ",
        "+ LENGTH(COALESCE(title_cn,'')) + LENGTH(COALESCE(path,''))),0) AS len ",
        "FROM media_files"), &[])
        .ok().flatten().unwrap_or_default();
    // 不能用 HashMap 的 Debug 当 key：Rust HashMap 迭代顺序随机，每次都会 miss，
    // 导致 2000+ 行黑名单精筛反复重算（曾让媒体库分页停在 120ms）。
    let fp = format!("{}|{}|{}|{}|{}|{}",
        fp.get("n").and_then(|v| v.as_i64()).unwrap_or(0),
        fp.get("max_id").and_then(|v| v.as_i64()).unwrap_or(0),
        fp.get("len").and_then(|v| v.as_i64()).unwrap_or(0),
        state.enabled, state.keywords.join(","), state.paths.join(","));
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Vec<i64>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let hidden = if let Some((at, ids)) = cache.lock().ok()
        .and_then(|g| g.get(&fp).map(|(a, b)| (*a, b.clone())))
        .filter(|(at, _)| at.elapsed() < StdDuration::from_secs(20))
    {
        let _ = at;
        ids
    } else {
        let rows: Vec<Value> = magic_db::rows(db_path,
            "SELECT id, filename, title_guess, title_cn, path FROM media_files", &[])
            .unwrap_or_default().into_iter().map(hashmap_to_value).collect();
        let kept = magic_blacklist::filter_rows(&rows, &magic_blacklist::filter_default_keys(), state);
        let kept_ids: HashSet<i64> = kept.iter()
            .filter_map(|r| r.get("id").and_then(|v| v.as_i64())).collect();
        let hidden: Vec<i64> = rows.iter()
            .filter_map(|r| r.get("id").and_then(|v| v.as_i64()))
            .filter(|id| !kept_ids.contains(id)).collect();
        if let Ok(mut guard) = cache.lock() {
            guard.insert(fp, (Instant::now(), hidden.clone()));
            if guard.len() > 32 { guard.clear(); }
        }
        hidden
    };
    if hidden.is_empty() {
        (String::new(), Vec::new())
    } else {
        let marks = vec!["?"; hidden.len()].join(",");
        (format!("{alias}.id NOT IN ({marks})"),
         hidden.into_iter().map(Value::from).collect())
    }
}

/// Python `int(v or 0)` 容错版。
fn int_or(v: Option<&Value>, default: i64) -> i64 {
    match v {
        None | Some(Value::Null) => default,
        Some(Value::Number(n)) => n
            .as_i64()
            .unwrap_or_else(|| n.as_f64().map(|f| f as i64).unwrap_or(default)),
        Some(Value::String(s)) => magic_core::util::py_int(s).unwrap_or(default),
        Some(Value::Bool(b)) => if *b { 1 } else { 0 },
        _ => default,
    }
}

/// Python `str(v or "")`。
fn py_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True".into() } else { "False".into() },
        Some(n @ Value::Number(_)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

/// Python `round(x, ndigits)`：格式化十进制正确舍入（half-even），
/// 与 magic-native 的 py_round2 同法，避免二进制误差。
fn py_round(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let pattern = format!("{:.1$}", x, ndigits);
    pattern.parse::<f64>().unwrap_or(0.0)
}

/// `_display_title_expr()`：按 title_lang_pref 决定 COALESCE 顺序。
fn display_title_expr(pref: &str) -> &'static str {
    let p = pref.to_lowercase();
    if p == "orig" || p == "original" || p == "en" || p == "jp" || p == "ja" {
        "COALESCE(f.custom_title, f.title_guess, f.title_cn)"
    } else {
        "COALESCE(f.custom_title, f.title_cn, f.title_guess)"
    }
}

/// `_session_ms_and_estimate(row)` → (毫秒, 是否估算)。
fn session_ms_and_estimate(row: &Value) -> (i64, bool) {
    let exact = int_or(row.get("watched_ms"), 0);
    if exact > 0 {
        return (exact, false);
    }
    let frm = int_or(row.get("from_ms"), 0).max(0);
    let to = int_or(row.get("to_ms"), 0).max(0);
    let mx = int_or(row.get("max_ms"), 0).max(0);
    let mut span = mx - frm;
    if span < 60_000 {
        return (0, false);
    }
    if to >= frm && (mx - to) as f64 > span as f64 * 0.5 {
        span = to - frm;
    }
    (span.max(0).min(12 * 3600 * 1000), true)
}

// ============================================================================
// get_versions(file_id)
// ============================================================================

/// `get_versions`：同一 (作品, 季, 集) 的全部文件版本。
pub fn get_versions(db_path: &str, file_id: i64) -> Value {
    let base = match query_row(
        db_path,
        concat!(
            "SELECT id, COALESCE(NULLIF(TRIM(COALESCE(title_cn, title_guess)), ''), filename) AS title, ",
            "season_no, episode_no FROM media_files WHERE id = ?"
        ),
        &[Value::from(file_id)],
    ) {
        Some(b) => b,
        None => return json!({"ok": false, "error": "文件不存在", "versions": []}),
    };
    if base.get("episode_no").map_or(true, |v| v.is_null()) {
        return json!({
            "ok": true,
            "versions": [{"file_id": base.get("id").cloned().unwrap_or(Value::Null),
                          "filename": "", "current": true}]
        });
    }
    let mut rows = query_rows(
        db_path,
        concat!(
            "SELECT f.id AS file_id, f.filename, f.path, f.size, f.deleted_at, ",
            "COALESCE(p.percent, 0) AS percent, COALESCE(p.completed, 0) AS completed ",
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id ",
            "WHERE COALESCE(NULLIF(TRIM(COALESCE(f.title_cn, f.title_guess)), ''), f.filename) = ? ",
            "AND COALESCE(f.season_no, 0) = COALESCE(?, 0) AND f.episode_no = ? ",
            "ORDER BY COALESCE(f.size, 0) DESC, f.id"
        ),
        &[
            base.get("title").cloned().unwrap_or(Value::Null),
            base.get("season_no").cloned().unwrap_or(Value::Null),
            base.get("episode_no").cloned().unwrap_or(Value::Null),
        ],
    );
    for row in &mut rows {
        if let Value::Object(m) = row {
            let cur = m.get("file_id").map(|v| int_or(Some(v), 0)).unwrap_or(0) == file_id;
            m.insert("current".into(), Value::Bool(cur));
        }
    }
    json!({"ok": true, "versions": rows})
}

// ============================================================================
// get_stats()
// ============================================================================

/// `get_stats`：5 个计数字段，黑名单粗筛。
pub fn get_stats(db_path: &str, state: &BlacklistState) -> Value {
    let (ban_sql, ban_params) = blacklist_clause(db_path, "f", state);
    let files_where = if ban_sql.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", ban_sql)
    };
    let prog_where = if ban_sql.is_empty() {
        String::new()
    } else {
        format!(" AND {}", ban_sql)
    };
    let sql = format!(
        concat!(
            "SELECT ",
            "(SELECT COUNT(*) FROM media_files f{}) AS files, ",
            "(SELECT COUNT(*) FROM watched_list) AS watched, ",
            "(SELECT COUNT(*) FROM watch_sessions) AS sessions, ",
            "(SELECT COUNT(*) FROM watch_progress p JOIN media_files f ON f.id = p.file_id ",
            "WHERE p.completed = 0 AND p.position_ms > 0{}) AS in_progress, ",
            "(SELECT COUNT(*) FROM watch_progress p JOIN media_files f ON f.id = p.file_id ",
            "WHERE p.completed = 1{}) AS completed"
        ),
        files_where, prog_where, prog_where
    );
    // Python tuple(ban_params) * 3：同一组参数重复三次。
    let mut params: Vec<Value> = Vec::new();
    for _ in 0..3 {
        params.extend(ban_params.iter().cloned());
    }
    query_row(db_path, &sql, &params).unwrap_or_else(|| json!({}))
}

// ============================================================================
// get_history(limit)
// ============================================================================

/// `get_history`：每个作品只留最新会话，黑名单行过滤。
pub fn get_history(db_path: &str, limit: i64, pref: &str, state: &BlacklistState) -> Value {
    let expr = display_title_expr(pref);
    let sql = format!(
        concat!(
            "SELECT s.*, f.filename, {expr} AS display_title, ",
            "f.season_no, f.episode_no, f.path ",
            "FROM watch_sessions s LEFT JOIN media_files f ON f.id = s.file_id ",
            "WHERE s.id IN (",
            "  SELECT MAX(t.id) FROM (",
            "    SELECT s2.id AS id, COALESCE(",
            "      NULLIF(TRIM(COALESCE(f2.title_cn, f2.title_guess)), ''),",
            "      'file::' || COALESCE(CAST(s2.file_id AS TEXT), CAST(-s2.id AS TEXT))",
            "    ) AS work_key",
            "    FROM watch_sessions s2 LEFT JOIN media_files f2 ON f2.id = s2.file_id",
            "  ) t GROUP BY t.work_key",
            ") ORDER BY s.started_at DESC LIMIT ?"
        ), expr = expr
    );
    let rows = query_rows(db_path, &sql, &[Value::from(limit)]);
    let keys: Vec<String> = ["display_title", "filename"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    Value::Array(magic_blacklist::filter_rows(&rows, &keys, state))
}

// ============================================================================
// get_watch_stats(days, now) —— 观影报告
// ============================================================================

use chrono::{Duration, NaiveDateTime};

/// 解析注入的 now（"YYYY-MM-DD HH:MM:SS"），失败回退到一个稳定占位时间。
/// parity 时调用方冻结 now，保证两通道日期边界一致。
fn parse_now(now: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(now, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(now, "%Y-%m-%dT%H:%M:%S"))
        .unwrap_or_else(|_| {
            NaiveDateTime::parse_from_str("2000-01-01 00:00:00", "%Y-%m-%d %H:%M:%S").unwrap()
        })
}

/// WatchStats 聚合出的单个作品行（Python works 里的 dict，files 是 set）。
struct WorkAgg {
    title: String,
    minutes: f64,
    sessions: i64,
    files: std::collections::HashSet<i64>,
    last_at: String,
    estimated: i64,
}

/// `get_watch_stats`：观影报告。
/// `now` 注入当前时间（对齐 Python datetime.now()），`days` 统计跨度。
pub fn get_watch_stats(
    db_path: &str,
    days: i64,
    pref: &str,
    state: &BlacklistState,
    now: &str,
) -> Value {
    // Python `int(days or 30)`：0 是 falsy → 30。
    let days = if days == 0 { 30 } else { days };
    let span = days.max(1).min(365);
    let now_dt = parse_now(now);
    let since_dt = now_dt - Duration::days(span - 1);
    let since = since_dt.format("%Y-%m-%d %H:%M:%S").to_string();

    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT s.started_at, COALESCE(s.watched_ms, 0) AS watched_ms, ",
        "s.from_ms, s.to_ms, s.max_ms, s.file_id, ",
        "{expr} AS title, f.season_no, f.episode_no ",
        "FROM watch_sessions s LEFT JOIN media_files f ON f.id = s.file_id ",
        "WHERE COALESCE(s.started_at, '') >= ?"
    ), expr = expr);
    let rows = query_rows(db_path, &sql, &[Value::String(since.clone())]);
    let keys: Vec<String> = vec!["title".to_string()];
    let rows = magic_blacklist::filter_rows(&rows, &keys, state);

    let mut daily: HashMap<String, (f64, i64, i64)> = HashMap::new(); // date -> (minutes, sessions, estimated)
    let mut works: Vec<WorkAgg> = Vec::new(); // 保序：Python dict 插入顺序 → sorted 稳定
    let mut work_index: HashMap<String, usize> = HashMap::new();
    let mut total_ms: i64 = 0;
    let mut estimated_sessions: i64 = 0;

    for row in &rows {
        let started = py_str(row.get("started_at"));
        let day: String = started.chars().take(10).collect();
        let (ms, estimated) = session_ms_and_estimate(row);
        if estimated {
            estimated_sessions += 1;
        }
        total_ms += ms;
        let mins = ms as f64 / 60000.0;
        if !day.is_empty() {
            let e = daily.entry(day.clone()).or_insert((0.0, 0, 0));
            e.0 += mins;
            e.1 += 1;
            e.2 += if estimated { 1 } else { 0 };
        }
        let mut title = py_str(row.get("title")).trim().to_string();
        if title.is_empty() {
            title = "（未关联文件）".to_string();
        }
        let idx = if let Some(i) = work_index.get(&title) {
            *i
        } else {
            let i = works.len();
            work_index.insert(title.clone(), i);
            works.push(WorkAgg {
                title: title.clone(),
                minutes: 0.0,
                sessions: 0,
                files: std::collections::HashSet::new(),
                last_at: String::new(),
                estimated: 0,
            });
            i
        };
        let w = &mut works[idx];
        w.minutes += mins;
        w.sessions += 1;
        w.estimated += if estimated { 1 } else { 0 };
        if let Some(fid) = row.get("file_id") {
            if !fid.is_null() {
                w.files.insert(int_or(Some(fid), 0));
            }
        }
        if started > w.last_at {
            w.last_at = started.clone();
        }
    }

    // series：从 span-1 天前到今天，每天一条（基于注入 now）。
    let mut series = Vec::new();
    for offset in (0..span).rev() {
        let d = (now_dt.date() - Duration::days(offset)).format("%Y-%m-%d").to_string();
        if let Some((minutes, sessions, estimated)) = daily.get(&d) {
            series.push(json!({"date": d, "minutes": py_round(*minutes, 1),
                               "sessions": sessions, "estimated": estimated}));
        } else {
            series.push(json!({"date": d, "minutes": 0.0, "sessions": 0, "estimated": 0}));
        }
    }

    // by_work：按 minutes 降序稳定排序，取前 20。
    let mut by_work: Vec<&mut WorkAgg> = works.iter_mut().collect();
    by_work.sort_by(|a, b| b.minutes.partial_cmp(&a.minutes).unwrap_or(std::cmp::Ordering::Equal));
    let by_work_json: Vec<Value> = by_work
        .into_iter()
        .take(20)
        .map(|w| {
            json!({
                "title": w.title,
                "minutes": py_round(w.minutes, 1),
                "sessions": w.sessions,
                "files": w.files.len(),
                "last_at": w.last_at,
                "estimated": w.estimated,
            })
        })
        .collect();

    let active_days = series
        .iter()
        .filter(|d| d.get("minutes").and_then(Value::as_f64).unwrap_or(0.0) > 0.0)
        .count() as i64;
    let totals = json!({
        "minutes": py_round(total_ms as f64 / 60000.0, 1),
        "hours": py_round(total_ms as f64 / 3600000.0, 2),
        "sessions": rows.len(),
        "active_days": active_days,
        "span_days": span,
        "avg_minutes_per_active_day": if active_days > 0 {
            py_round((total_ms as f64 / 60000.0) / active_days as f64, 1)
        } else { 0.0 },
        "works": works.len(),
        "estimated_sessions": estimated_sessions,
    });

    let progress = query_row(
        db_path,
        concat!(
            "SELECT COUNT(*) AS total, ",
            "COALESCE(SUM(CASE WHEN completed = 1 THEN 1 ELSE 0 END), 0) AS done ",
            "FROM watch_progress"
        ),
        &[],
    ).unwrap_or_else(|| json!({}));
    let total_files = int_or(progress.get("total"), 0);
    let done_files = int_or(progress.get("done"), 0);

    json!({
        "ok": true,
        "days": span,
        "since": since,
        "daily": series,
        "by_work": by_work_json,
        "totals": totals,
        "completion": {
            "files": total_files,
            "completed": done_files,
            "rate": if total_files > 0 {
                py_round(done_files as f64 / total_files as f64 * 100.0, 1)
            } else { 0.0 },
        },
        "note": concat!(
            "优先按连续播放计（快进与拖进度条不计）；时长统计上线前的旧会话按播放区间保守估算，",
            "标「估」与精确时长区分。同一集重看会累计。"
        ),
    })
}

// ============================================================================
// get_watch_calendar(month, now) —— 观看日历
// ============================================================================

/// `get_watch_calendar`：某个月每天看了多少分钟。
pub fn get_watch_calendar(
    db_path: &str,
    month: &str,
    pref: &str,
    state: &BlacklistState,
    now: &str,
) -> Value {
    let text = month.trim();
    let valid = {
        let b = text.as_bytes();
        b.len() == 7 && b[4] == b'-' && b[0..4].iter().all(u8::is_ascii_digit)
            && b[5..7].iter().all(u8::is_ascii_digit)
    };
    let text = if valid {
        text.to_string()
    } else {
        parse_now(now).format("%Y-%m").to_string()
    };
    let prefix = format!("{}-", text);

    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT s.started_at, COALESCE(s.watched_ms, 0) AS watched_ms, ",
        "s.from_ms, s.to_ms, s.max_ms, {expr} AS title ",
        "FROM watch_sessions s LEFT JOIN media_files f ON f.id = s.file_id ",
        "WHERE COALESCE(s.started_at, '') LIKE ?"
    ), expr = expr);
    let rows = query_rows(db_path, &sql, &[Value::String(format!("{}%", prefix))]);
    let keys: Vec<String> = vec!["title".to_string()];
    let rows = magic_blacklist::filter_rows(&rows, &keys, state);

    // days: day -> (minutes, sessions, estimated)  + title counts（保序取 max）
    let mut days: HashMap<String, (f64, i64, i64)> = HashMap::new();
    let mut titles: HashMap<String, Vec<(String, usize)>> = HashMap::new(); // day -> [(title,count)] 保序
    let mut estimated_sessions: i64 = 0;
    for row in &rows {
        let started = py_str(row.get("started_at"));
        // Python [8:10]
        let day: String = started.chars().skip(8).take(2).collect();
        if day.is_empty() {
            continue;
        }
        let (ms, estimated) = session_ms_and_estimate(row);
        if estimated {
            estimated_sessions += 1;
        }
        let e = days.entry(day.clone()).or_insert((0.0, 0, 0));
        e.0 += ms as f64 / 60000.0;
        e.1 += 1;
        e.2 += if estimated { 1 } else { 0 };
        let title = py_str(row.get("title"));
        let counts = titles.entry(day.clone()).or_default();
        if let Some(pair) = counts.iter_mut().find(|(t, _)| *t == title) {
            pair.1 += 1;
        } else {
            counts.push((title, 1));
        }
    }

    let mut day_keys: Vec<String> = days.keys().cloned().collect();
    day_keys.sort(); // sorted(days.items())
    let mut out = Vec::new();
    for day in day_keys {
        let (minutes, sessions, estimated) = days[&day];
        let top_title = titles
            .get(&day)
            .and_then(|counts| {
                counts
                    .iter()
                    .max_by_key(|(_, c)| *c)
                    .map(|(t, _)| t.clone())
            })
            .unwrap_or_default();
        out.push(json!({
            "day": day,
            "date": format!("{}{}", prefix, day),
            "minutes": py_round(minutes, 1),
            "sessions": sessions,
            "estimated": estimated,
            "top_title": top_title,
        }));
    }
    let total_minutes: f64 = out
        .iter()
        .map(|d| d.get("minutes").and_then(Value::as_f64).unwrap_or(0.0))
        .sum();
    json!({
        "ok": true,
        "month": text,
        "days": out,
        "total_minutes": py_round(total_minutes, 1),
        "estimated_sessions": estimated_sessions,
    })
}

// ============================================================================
// get_work_meta(work_keys) —— 批量作品标注
// ============================================================================

/// `get_work_meta`：work_key → {rating, tags, updated_at}。空 keys 直接返回空。
pub fn get_work_meta(db_path: &str, work_keys: &[Value]) -> Value {
    let keys: Vec<String> = work_keys
        .iter()
        .map(|v| py_str(Some(v)))
        .filter(|s| !s.is_empty())
        .collect();
    if keys.is_empty() {
        return json!({"ok": true, "items": {}});
    }
    let marks = vec!["?"; keys.len()].join(",");
    let sql = format!("SELECT work_key, rating, tags, updated_at FROM work_meta WHERE work_key IN ({})", marks);
    let params: Vec<Value> = keys.into_iter().map(Value::String).collect();
    let rows = query_rows(db_path, &sql, &params);
    let mut items = Map::new();
    for row in rows {
        if let Value::Object(m) = row {
            if let Some(key) = m.get("work_key").map(|v| py_str(Some(v))) {
                items.insert(key, Value::Object(m));
            }
        }
    }
    json!({"ok": true, "items": Value::Object(items)})
}

// ============================================================================
// get_episode_review(limit) —— 集数待确认
// ============================================================================

/// `get_episode_review`：低置信度集数文件，黑名单行过滤。
/// `total` 是过滤**前**的行数（对齐 Python：filter_rows 后的列表 + len(rows)）。
pub fn get_episode_review(db_path: &str, limit: i64, pref: &str, state: &BlacklistState) -> Value {
    let limit = if limit == 0 { 200 } else { limit }; // Python `int(limit or 200)`
    let limit = limit.max(1).min(1000);
    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT f.id, f.filename, {expr} AS display_title, f.season_no, f.episode_no, ",
        "f.episode_source, f.path ",
        "FROM media_files f ",
        "WHERE f.episode_confidence = 'low' AND COALESCE(f.deleted_at, '') = '' ",
        "ORDER BY f.filename COLLATE NOCASE LIMIT ?"
    ), expr = expr);
    let rows = query_rows(db_path, &sql, &[Value::from(limit)]);
    let total = rows.len();
    let keys: Vec<String> = vec!["display_title".to_string(), "filename".to_string()];
    let filtered = magic_blacklist::filter_rows(&rows, &keys, state);
    json!({"ok": true, "rows": filtered, "total": total})
}

// ============================================================================
// get_watched_list(limit, keyword) —— 看过的列表
// ============================================================================

/// `get_watched_list`：按作品名/中文名/原文/备注搜索，LIKE 转义字面量，黑名单过滤。
/// size<=0 表示全部。
pub fn get_watched_list(db_path: &str, limit: i64, keyword: &str, state: &BlacklistState) -> Value {
    let size = limit; // Python try int(limit) except → 500；CLI/代理层保证已转 int
    let kw = keyword.trim();
    let mut sql = String::from("SELECT * FROM watched_list WHERE 1=1");
    let mut params: Vec<Value> = Vec::new();
    if !kw.is_empty() {
        let escaped = kw.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let like = format!("%{}%", escaped);
        sql.push_str(concat!(
            " AND (title LIKE ? ESCAPE '\\' OR COALESCE(title_cn,'') LIKE ? ESCAPE '\\' ",
            "OR COALESCE(raw_text,'') LIKE ? ESCAPE '\\' ",
            "OR COALESCE(note,'') LIKE ? ESCAPE '\\')"
        ));
        for _ in 0..4 {
            params.push(Value::String(like.clone()));
        }
    }
    sql.push_str(" ORDER BY id DESC");
    let rows = query_rows(db_path, &sql, &params);
    let keys: Vec<String> = vec!["title".to_string(), "title_cn".to_string(), "raw_text".to_string()];
    let filtered = magic_blacklist::filter_rows(&rows, &keys, state);
    if size > 0 {
        Value::Array(filtered.into_iter().take(size as usize).collect())
    } else {
        Value::Array(filtered)
    }
}

// ============================================================================
// get_directories() —— 目录列表（含文件计数）
// ============================================================================

/// `get_directories`：scanner.list_directories() 的纯 DB 读。
pub fn get_directories(db_path: &str) -> Value {
    Value::Array(query_rows(
        db_path,
        concat!(
            "SELECT d.*, (SELECT COUNT(*) FROM media_files f WHERE f.dir_id = d.id) AS files ",
            "FROM directories d ORDER BY d.id"
        ),
        &[],
    ))
}

// ============================================================================
// scrape_cache_stats(now) —— 刮削缓存统计
// ============================================================================

/// `scrape_cache_stats`：metadata.scrape_cache_stats() 的纯 DB 读。now 注入对齐 db.now()。
pub fn scrape_cache_stats(db_path: &str, now: &str) -> Value {
    let total = magic_db::scalar(db_path, "SELECT COUNT(*) FROM scrape_cache", &[])
        .ok()
        .map(|v| int_or(Some(&v), 0))
        .unwrap_or(0);
    let expired = magic_db::scalar(
        db_path,
        "SELECT COUNT(*) FROM scrape_cache WHERE expires_at IS NOT NULL AND expires_at <= ?",
        &[Value::String(now.to_string())],
    )
    .ok()
    .map(|v| int_or(Some(&v), 0))
    .unwrap_or(0);
    let mut by_status = Map::new();
    for row in query_rows(
        db_path,
        "SELECT status, COUNT(*) AS n FROM scrape_cache GROUP BY status",
        &[],
    ) {
        if let Value::Object(m) = row {
            let status = m.get("status").map(|v| py_str(Some(v))).unwrap_or_default();
            let n = m.get("n").cloned().unwrap_or(Value::Null);
            by_status.insert(status, n);
        }
    }
    json!({"total": total, "expired": expired, "by_status": Value::Object(by_status)})
}

// ============================================================================
// get_media_files(keyword, limit) —— 平铺媒体文件列表
// ============================================================================

/// `get_media_files`：平铺列表，display_title + watch_progress 左连接 + blacklist SQL 粗筛。
pub fn get_media_files(db_path: &str, keyword: &str, limit: i64, pref: &str, state: &BlacklistState) -> Value {
    let like = format!("%{}%", keyword.trim());
    let expr = display_title_expr(pref);
    let (ban_sql, ban_params) = blacklist_clause(db_path, "f", state);
    let mut sql = format!(concat!(
        "SELECT f.*, {expr} AS display_title, ",
        "p.position_ms, p.percent, p.completed, p.last_played_at ",
        "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id ",
        "WHERE (f.filename LIKE ? OR COALESCE(f.title_guess,'') LIKE ? ",
        "OR COALESCE(f.title_cn,'') LIKE ? OR COALESCE(f.custom_title,'') LIKE ?)"
    ), expr = expr);
    if !ban_sql.is_empty() {
        sql.push_str(" AND ");
        sql.push_str(&ban_sql);
    }
    sql.push_str(" ORDER BY f.id DESC LIMIT ?");
    let mut params: Vec<Value> = vec![
        Value::String(like.clone()), Value::String(like.clone()),
        Value::String(like.clone()), Value::String(like),
    ];
    params.extend(ban_params);
    params.push(Value::from(limit));
    Value::Array(query_rows(db_path, &sql, &params))
}

// ============================================================================
// get_completed / get_continue_watching_rows —— 继续观看页的主体行查询
// ============================================================================
// 这两个方法只把「主体 SQL + blacklist 过滤」下沉到 Rust，返回裸行。
// 树依赖的 helper（_attach_work_titles / _completed_followups）留 Python 代理层：
// 它们依赖 get_media_tree 缓存对象 + player_adjacent，且 _attach_work_titles 有异常吞噬语义。

/// `get_completed`：已看完条目主体行。
/// limit 语义：Python `int(limit)` **不钳制**，原值传给 SQLite LIMIT（负数=不限，0=空）。
/// WHERE 不排除 dismissed / deleted_at（对齐 Python：回收站文件仍可读）。
pub fn get_completed(db_path: &str, limit: i64, pref: &str, state: &BlacklistState) -> Value {
    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, {expr} AS display_title, ",
        "f.season_no, f.episode_no ",
        "FROM watch_progress p JOIN media_files f ON f.id = p.file_id ",
        "WHERE p.completed = 1 ORDER BY p.last_played_at DESC LIMIT ?"
    ), expr = expr);
    let rows = query_rows(db_path, &sql, &[Value::from(limit)]);
    let keys: Vec<String> = vec!["display_title".into(), "filename".into(), "title_guess".into()];
    Value::Array(magic_blacklist::filter_rows(&rows, &keys, state))
}

/// `get_continue_watching_rows`：未看完条目主体行。
/// size 由 Python 代理层 `max(1, int(limit or 50))` 算好后传入，Rust 不做二次钳制。
/// WHERE：completed=0 AND position_ms>0 AND dismissed_at IS NULL。
pub fn get_continue_watching_rows(
    db_path: &str, size: i64, pref: &str, state: &BlacklistState,
) -> Value {
    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, {expr} AS display_title, ",
        "f.season_no, f.episode_no ",
        "FROM watch_progress p JOIN media_files f ON f.id = p.file_id ",
        "WHERE p.completed = 0 AND p.position_ms > 0 AND p.dismissed_at IS NULL ",
        "ORDER BY p.last_played_at DESC LIMIT ?"
    ), expr = expr);
    let rows = query_rows(db_path, &sql, &[Value::from(size)]);
    let keys: Vec<String> = vec!["display_title".into(), "filename".into(), "title_guess".into()];
    Value::Array(magic_blacklist::filter_rows(&rows, &keys, state))
}

// ============================================================================
// media_files_page_rows —— 媒体库分页主体行 + 计数元数据
// ============================================================================
// 复刻 api.py::_media_filters + get_media_files_page 的「主体 SELECT + blacklist
// 精确过滤 + 分页元数据」。缓存 / _attach_versions / 树 / 封面解析留 Python 代理层。
// with_cover/no_cover 的封面解析结果通过 covered_ids 注入（None=未启用该筛选）。

fn media_sort_expr(sort: &str) -> &'static str {
    match sort.trim().to_lowercase().as_str() {
        "name" => "f.filename COLLATE NOCASE ASC",
        "cn" => "COALESCE(f.title_cn, f.title_guess, f.filename) COLLATE NOCASE ASC",
        "size" => "COALESCE(f.size, 0) DESC, f.id DESC",
        "progress" => "COALESCE(p.percent, 0) DESC, f.id DESC",
        _ => "f.id DESC", // newest 及未知键回退
    }
}

/// 复刻 `_media_filters`：返回 (where, params)。ban 条件在此加入。
/// covered_ids: None = 未启用封面筛选；Some(v) = 筛选结果（with_cover/no_cover）。
fn media_filters(
    db_path: &str, options: &Value, pref: &str, state: &BlacklistState, covered_ids: Option<&[i64]>,
) -> (String, Vec<Value>) {
    let get_str = |k: &str| -> String {
        options.get(k).map(|v| py_str(Some(v)).trim().to_string()).unwrap_or_default()
    };
    let keyword = get_str("keyword");
    let escaped = keyword.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let like = format!("%{}%", escaped);

    let directory_id = int_or(options.get("directory_id"), 0);
    let match_state = get_str("match_state").to_lowercase();

    let mut conditions: Vec<String> = vec!["1=1".into()];
    let mut params: Vec<Value> = Vec::new();
    if !keyword.is_empty() {
        conditions.push(concat!(
            "(f.filename LIKE ? ESCAPE '\\' OR COALESCE(f.title_guess,'') LIKE ? ESCAPE '\\' ",
            "OR COALESCE(f.title_cn,'') LIKE ? ESCAPE '\\' ",
            "OR COALESCE(f.custom_title,'') LIKE ? ESCAPE '\\' ",
            "OR COALESCE(f.title_raw,'') LIKE ? ESCAPE '\\' ",
            "OR COALESCE(f.path,'') LIKE ? ESCAPE '\\')"
        ).into());
        for _ in 0..6 {
            params.push(Value::String(like.clone()));
        }
    }
    if directory_id > 0 {
        conditions.push("f.dir_id = ?".into());
        params.push(Value::from(directory_id));
    }
    match match_state.as_str() {
        "matched" => conditions.push("f.title_cn IS NOT NULL AND f.title_cn <> ''".into()),
        "unmatched" => conditions.push("COALESCE(f.title_cn,'') = ''".into()),
        "progress" => conditions.push("COALESCE(p.position_ms, 0) > 0".into()),
        _ => {}
    }
    // 黑名单：预计算隐藏 id（参数顺序在封面之前）
    let (ban_sql, ban_params) = blacklist_clause(db_path, "f", state);
    if !ban_sql.is_empty() {
        conditions.push(ban_sql);
        params.extend(ban_params);
    }
    // 封面筛选：covered_ids 由 Python 侧解析后注入
    if match_state == "with_cover" || match_state == "no_cover" {
        if let Some(covered) = covered_ids {
            if !covered.is_empty() {
                let marks = vec!["?"; covered.len()].join(",");
                let op = if match_state == "with_cover" { "IN" } else { "NOT IN" };
                conditions.push(format!("f.id {} ({})", op, marks));
                let mut sorted = covered.to_vec();
                sorted.sort();
                for id in sorted {
                    params.push(Value::from(id));
                }
            } else if match_state == "with_cover" {
                conditions.push("0=1".into());
            }
        }
    }
    let _ = pref; // display_title_expr 在主体 SELECT 处用
    (conditions.join(" AND "), params)
}

/// `get_media_files_page` 的主体行 + 分页元数据。
/// 返回 {rows, total, total_all, page, page_size, pages, from, to}。
pub fn media_files_page_rows(
    db_path: &str,
    options: &Value,
    pref: &str,
    state: &BlacklistState,
    page: i64,
    size: i64,
    covered_ids: Option<&[i64]>,
) -> Value {
    // total_all：只按黑名单口径（Python 1410-1413 单独查，与 where 不同）
    let (ban_sql, ban_params) = blacklist_clause(db_path, "f", state);
    let mut sql_all = String::from("SELECT COUNT(*) FROM media_files f");
    let mut p_all: Vec<Value> = Vec::new();
    if !ban_sql.is_empty() {
        sql_all.push_str(" WHERE ");
        sql_all.push_str(&ban_sql);
        p_all = ban_params;
    }
    let total_all = query_row(db_path, &sql_all, &p_all)
        .and_then(|r| r.get("COUNT(*)").cloned())
        .map(|v| int_or(Some(&v), 0))
        .unwrap_or(0);

    let (where_sql, params) = media_filters(db_path, options, pref, state, covered_ids);
    let total_before = query_row(
        db_path,
        &format!("SELECT COUNT(*) FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id WHERE {}", where_sql),
        &params,
    ).and_then(|r| r.get("COUNT(*)").cloned()).map(|v| int_or(Some(&v), 0)).unwrap_or(0);

    let sort = options.get("sort").map(|v| py_str(Some(v))).unwrap_or_default();
    let expr = display_title_expr(pref);
    let mut sql = format!(concat!(
        "SELECT f.*, {expr} AS display_title, ",
        "p.position_ms, p.percent, p.completed, p.last_played_at ",
        "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id ",
        "WHERE {where_sql} ORDER BY {order}"
    ), expr = expr, where_sql = where_sql, order = media_sort_expr(&sort));
    let mut qp = params.clone();
    if size > 0 {
        sql.push_str(" LIMIT ? OFFSET ?");
        qp.push(Value::from(size));
        qp.push(Value::from((page - 1) * size));
    }
    let rows = query_rows(db_path, &sql, &qp);
    // blacklist 精确过滤（完整默认键），dropped 只扣当前页
    let kept = magic_blacklist::filter_rows(&rows, &magic_blacklist::filter_default_keys(), state);
    let dropped = rows.len() as i64 - kept.len() as i64;

    let (total, pages, first, last) = if size > 0 {
        let total = (total_before - dropped).max(0);
        let pages = ((total + size - 1) / size).max(1);
        let offset = (page - 1) * size;
        let f = if offset < total { offset + 1 } else { 0 };
        let l = if f > 0 { (offset + size).min(total) } else { 0 };
        (total, pages, f, l)
    } else {
        (total_before, 1, if total_before > 0 { 1 } else { 0 }, total_before)
    };

    json!({
        "rows": kept, "total": total, "total_all": total_all,
        "page": page, "page_size": size, "pages": pages, "from": first, "to": last,
    })
}

// ============================================================================
// media_tree_rows —— 剧集树视图的主体行查询
// ============================================================================
// 复用 media_filters；SELECT 固定列集（非 f.*），固定排序，不分页。
// 树构建 / 分组剪枝 / 目录 / work_labels / 双缓存留 Python 代理层。

/// `get_media_tree` 的主体行：过滤 + 固定列集 + 固定排序。返回裸行数组。
pub fn media_tree_rows(
    db_path: &str,
    options: &Value,
    pref: &str,
    state: &BlacklistState,
    covered_ids: Option<&[i64]>,
) -> Value {
    let (where_sql, params) = media_filters(db_path, options, pref, state, covered_ids);
    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT f.id, f.dir_id, f.path, f.filename, f.size, f.title_raw, ",
        "f.title_guess, f.title_cn, f.match_by, f.season_no, f.episode_no, f.year, ",
        "f.status, f.deleted_at, {expr} AS display_title, ",
        "p.position_ms, p.percent, p.completed, p.last_played_at ",
        "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id ",
        "WHERE {where_sql} ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC"
    ), expr = expr, where_sql = where_sql);
    let rows = query_rows(db_path, &sql, &params);
    Value::Array(magic_blacklist::filter_rows(&rows, &magic_blacklist::filter_default_keys(), state))
}

// ============================================================================
// media_wall_rows —— 剧集墙视图的主体行查询
// ============================================================================
// 复用 media_filters；列集比 tree 版少（无 size/year/status），固定排序，不分页。
// 树 / 封面 / watched 匹配 / 卡片聚合 / 双缓存留 Python 代理层。

/// `get_poster_wall` 的主体行：过滤 + 固定列集 + 固定排序。返回裸行数组。
pub fn media_wall_rows(
    db_path: &str,
    options: &Value,
    pref: &str,
    state: &BlacklistState,
    covered_ids: Option<&[i64]>,
) -> Value {
    let (where_sql, params) = media_filters(db_path, options, pref, state, covered_ids);
    let expr = display_title_expr(pref);
    let sql = format!(concat!(
        "SELECT f.id, f.dir_id, f.path, f.filename, f.title_raw, f.title_guess, ",
        "f.title_cn, f.match_by, f.season_no, f.episode_no, f.deleted_at, ",
        "{expr} AS display_title, ",
        "p.position_ms, p.percent, p.completed, p.last_played_at ",
        "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id ",
        "WHERE {where_sql} ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC"
    ), expr = expr, where_sql = where_sql);
    let rows = query_rows(db_path, &sql, &params);
    Value::Array(magic_blacklist::filter_rows(&rows, &magic_blacklist::filter_default_keys(), state))
}
