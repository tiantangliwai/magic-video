//! 剧集墙 / 媒体库分组结果缓存（对齐 app/api.py 的 _db_signature + _MEDIA_CACHE_TTL）。
//!
//! 关键约束：绝不能用数据库文件 mtime。托盘守护每 3 秒写一次播放进度，
//! mtime 一直变会让缓存永远失效——这正是 Python 版注释里强调的坑。
//! 这里只统计影响分组的字段：媒体行数 / 最大 id / 文件名与中文名总长度 / 软删除行数 /
//! watched_list 行数与标题长度；再叠加「看过的列表」与 subjects 封面的行数。
//! 播放进度位置变化不影响分组与卡片，故意不纳入。

use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(20);

struct Entry {
    at: Instant,
    key: String,
    value: Value,
}

static CACHE: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);

/// 纯数据指纹：不写库、不读 mtime，只读聚合字段。
pub fn fingerprint(db_path: &str) -> String {
    let m = magic_db::row(db_path,
        "SELECT COUNT(*) AS n, COALESCE(MAX(id),0) AS max_id, \
         COALESCE(SUM(LENGTH(filename)),0) AS fn, \
         COALESCE(SUM(LENGTH(COALESCE(title_cn,''))),0) AS cn, \
         COALESCE(SUM(CASE WHEN COALESCE(deleted_at,'')<>'' THEN 1 ELSE 0 END),0) AS del \
         FROM media_files", &[]).ok().flatten().unwrap_or_default();
    let w = magic_db::row(db_path,
        "SELECT COUNT(*) AS n, COALESCE(SUM(LENGTH(COALESCE(title,'')) \
         + LENGTH(COALESCE(title_cn,''))),0) AS wl FROM watched_list", &[])
        .ok().flatten().unwrap_or_default();
    let s = magic_db::scalar(db_path,
        "SELECT COUNT(*) FROM subjects WHERE COALESCE(cover_local,'')<>''", &[])
        .ok().and_then(|v| v.as_i64()).unwrap_or(0);
    // 追剧列表的下载状态 / 顺序 / 更新时间会直接改变 get_watchlist 的返回体；
    // 扫描目录改动会改变 watched_folders 的候选根目录。两者都纳入指纹，
    // 但纯播放进度写入（watch_progress）仍不纳入，守护不会击穿缓存。
    let q = magic_db::row(db_path,
        "SELECT COUNT(*) AS n, COALESCE(MAX(id),0) AS max_id, \
         COALESCE(SUM(LENGTH(title)),0) AS t, COALESCE(SUM(downloaded),0) AS d, \
         COALESCE(SUM(sort_order),0) AS ord FROM watchlist", &[])
        .ok().flatten().unwrap_or_default();
    let d = magic_db::row(db_path,
        "SELECT COUNT(*) AS n, COALESCE(SUM(LENGTH(path)),0) AS p FROM directories", &[])
        .ok().flatten().unwrap_or_default();
    let tail = format!("{}-{}-{}-{}-{}-{}-{}",
        ival(&w, "wl"), s,
        ival(&q, "n"), ival(&q, "max_id"), ival(&q, "t"), ival(&q, "d") + ival(&q, "ord"),
        ival(&d, "n") + ival(&d, "p"),
    );
    format!("{}|{}|{}|{}|{}|{}|{}|{}",
        db_path,
        ival(&m, "n"), ival(&m, "max_id"), ival(&m, "fn"), ival(&m, "cn"), ival(&m, "del"),
        ival(&w, "n"), tail,
    )
}

fn ival(row: &std::collections::HashMap<String, Value>, key: &str) -> i64 {
    row.get(key).and_then(|v| v.as_i64()).unwrap_or(0)
}

/// 读缓存：视图 key + 数据指纹都一致且未过期才命中。
pub fn get(view: &str, fp: &str, cache_key: &str) -> Option<Value> {
    let guard = CACHE.lock().ok()?;
    let map = guard.as_ref()?;
    let entry = map.get(cache_key)?;
    if entry.at.elapsed() < TTL && entry.key == fp && entry.value.get("__view").and_then(|v| v.as_str()) == Some(view) {
        let mut value = entry.value.clone();
        if let Some(obj) = value.as_object_mut() { obj.remove("__view"); }
        return Some(value);
    }
    None
}

/// 写缓存：内部打上视图标记，取回时剥掉，不污染 API 返回体。
pub fn put(cache_key: &str, fp: &str, view: &str, value: &Value) {
    if let Ok(mut guard) = CACHE.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        let mut stored = value.clone();
        if let Some(obj) = stored.as_object_mut() { obj.insert("__view".into(), Value::String(view.to_string())); }
        map.insert(cache_key.to_string(), Entry { at: Instant::now(), key: fp.to_string(), value: stored });
        // 防止无限增长：超过 32 条丢掉最旧的
        if map.len() > 32 {
            if let Some(oldest) = map.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone()) {
                map.remove(&oldest);
            }
        }
    }
}
