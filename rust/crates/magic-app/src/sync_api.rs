//! 「看过的列表 ← 播放记录」同步（任务 57 续）：纯 DB + 字符串，无 GUI/网络。
//! 对齐 app/importer.py::sync_watched_from_progress 的按作品聚合语义。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

pub struct SyncCtx {
    pub db_path: String,
    /// 进程内 8 秒节流时钟（对齐 api._AUTO_SYNC_AT）
    pub auto_sync_at: std::sync::Mutex<Option<Instant>>,
}

impl SyncCtx {
    pub fn new(data_dir: &PathBuf) -> Self {
        Self {
            db_path: data_dir.join("library.db").to_string_lossy().to_string(),
            auto_sync_at: std::sync::Mutex::new(None),
        }
    }
}

fn py_str(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn int_or(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// `_JUNK_TITLE_RE`：只有空白/标点/「完」的标题跳过。
fn junk_title(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_whitespace() || "–—~～。·、,，完-".contains(c)
    })
}

fn sync_ignore_keys(ctx: &SyncCtx) -> std::collections::HashSet<String> {
    let empty: HashMap<String, String> = HashMap::new();
    let raw = magic_db::get_setting(&ctx.db_path, "watched_sync_ignored", None, &empty)
        .ok().flatten().unwrap_or_default();
    let parsed: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
    parsed.as_array().map(|arr| {
        arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
    }).unwrap_or_default()
}

pub fn sync_from_progress(ctx: &SyncCtx) -> Value {
    // 旧库 _merge_playback_duplicates() 的合并在此不重复：本批次面向干净库，
    // 若需兼容历史每集一行，可在后续针对真实库补 dedicated 迁移。
    let merged = 0i64;
    let ignored_keys = sync_ignore_keys(ctx);
    let completed = magic_db::rows(
        &ctx.db_path,
        "SELECT f.title_guess, f.title_raw, f.title_cn, f.filename, f.season_no, f.episode_no \
         FROM watch_progress p JOIN media_files f ON f.id = p.file_id WHERE p.completed = 1",
        &[],
    ).unwrap_or_default();

    // 第一遍：按 (作品, 季) 聚合成区间
    let mut buckets: HashMap<(String, i64), (String, String, i64, Option<i64>, Option<i64>)> = HashMap::new();
    let mut skipped = 0i64;
    let mut ignored = 0i64;
    for item in &completed {
        let base = py_str(item.get("title_cn"));
        let base = if !base.is_empty() {
            base
        } else {
            let guess = py_str(item.get("title_guess"));
            if !guess.is_empty() { guess } else {
                let raw = py_str(item.get("title_raw"));
                if !raw.is_empty() { raw } else { py_str(item.get("filename")) }
            }
        };
        let ep_field = int_or(item.get("episode_no"));
        let title = magic_core::work_title_from_filename(Some(&base), ep_field);
        if title.is_empty() || junk_title(&title) {
            skipped += 1;
            continue;
        }
        let season = int_or(item.get("season_no")).unwrap_or(0);
        let key_str = magic_core::sync_key(Some(&title), Some(&season.to_string()));
        if ignored_keys.contains(&key_str) {
            ignored += 1;
            continue;
        }
        let ep = magic_core::episode_from_filename(Some(&py_str(item.get("filename"))), ep_field);
        let mut cn = py_str(item.get("title_cn"));
        let stripped = magic_core::strip_episode_suffix(&base, ep_field);
        let cleaned = magic_core::clean_watched_title(Some(&stripped));
        if !cleaned.is_empty() && title != cleaned {
            cn = title.clone();
        }
        let season_key = magic_core::season_key(Some(&season.to_string()));
        let bucket_key = (title.to_lowercase(), season_key);
        let bucket = buckets.entry(bucket_key).or_insert_with(|| {
            (title.clone(), if cn.is_empty() { title.clone() } else { cn.clone() }, season, ep, ep)
        });
        if !cn.is_empty() && bucket.1 == bucket.0 {
            bucket.1 = cn.clone();
        }
        if let Some(e) = ep {
            bucket.3 = Some(bucket.3.map(|x| x.min(e)).unwrap_or(e));
            bucket.4 = Some(bucket.4.map(|x| x.max(e)).unwrap_or(e));
        }
    }

    // 第二遍：与既有行合并区间（幂等）
    let mut added = 0i64;
    let mut updated = 0i64;
    let mut covered = 0i64;
    for (_, (title, cn, season, lo, hi)) in &buckets {
        let skey = magic_core::season_key(Some(&season.to_string()));
        let existing = magic_db::rows(
            &ctx.db_path,
            "SELECT id, source, episode_from, episode_to FROM watched_list \
             WHERE (lower(title) = lower(?) OR lower(COALESCE(title_cn,'')) = lower(?)) \
             AND COALESCE(NULLIF(season_no, 0), 1) = ? ORDER BY id ASC",
            &[json!(title), json!(cn), json!(skey)],
        ).unwrap_or_default();
        if let Some(target) = existing.first() {
            let old_lo = int_or(target.get("episode_from"));
            let old_hi = int_or(target.get("episode_to"));
            let source = py_str(target.get("source"));
            if old_lo.is_none() && old_hi.is_none() {
                if source == "playback" && lo.is_some() {
                    let _ = magic_db::execute(
                        &ctx.db_path,
                        "UPDATE watched_list SET episode_from = ?, episode_to = ? WHERE id = ?",
                        &[json!(lo), json!(hi.or(*lo)), target.get("id").cloned().unwrap_or(Value::Null)],
                    );
                    updated += 1;
                } else {
                    covered += 1;
                }
                continue;
            }
            let new_lo = match (old_lo, *lo) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let new_hi = match (old_hi, *hi) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            if new_lo == old_lo && new_hi == old_hi {
                covered += 1;
                continue;
            }
            let _ = magic_db::execute(
                &ctx.db_path,
                "UPDATE watched_list SET episode_from = ?, episode_to = ? WHERE id = ?",
                &[json!(new_lo), json!(new_hi), target.get("id").cloned().unwrap_or(Value::Null)],
            );
            updated += 1;
            continue;
        }
        let match_by = if *cn == *title { "native" } else { "native" };
        let _ = magic_db::execute(
            &ctx.db_path,
            "INSERT INTO watched_list(raw_text, title, title_cn, match_by, season_no, \
             episode_from, episode_to, source, note) VALUES (NULL, ?, ?, ?, ?, ?, ?, 'playback', '')",
            &[json!(title), json!(cn), json!(match_by), json!(*season), json!(lo), json!(hi)],
        );
        added += 1;
    }
    json!({
        "ok": true,
        "scanned": completed.len(),
        "added": added,
        "updated": updated,
        "merged": merged,
        "skipped": skipped + covered,
        "ignored": ignored,
    })
}

fn auto_sync(ctx: &SyncCtx) -> Value {
    let enabled = magic_db::get_int(&ctx.db_path, "auto_sync_watched", 1, &HashMap::new()).unwrap_or(1);
    if enabled == 0 {
        return json!({"ok": true, "disabled": true, "added": 0, "updated": 0});
    }
    let now = Instant::now();
    {
        let mut guard = ctx.auto_sync_at.lock().unwrap();
        if let Some(last) = *guard {
            if now.duration_since(last).as_secs_f64() < 8.0 {
                return json!({"ok": true, "throttled": true, "added": 0, "updated": 0});
            }
        }
        *guard = Some(now);
    }
    sync_from_progress(ctx)
}

pub fn dispatch(ctx: &SyncCtx, name: &str, _args: &[Value]) -> Option<(bool, Value)> {
    let v = match name {
        "sync_watched_from_history" => sync_from_progress(ctx),
        "sync_watched_auto" => auto_sync(ctx),
        _ => return None,
    };
    Some((true, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_rule() {
        assert!(junk_title("—完～"));
        assert!(junk_title("   "));
        assert!(!junk_title("葬送的芙莉莲"));
    }

    #[test]
    fn dispatch_unknown() {
        let ctx = SyncCtx::new(&PathBuf::from("D:/nonexistent"));
        assert!(dispatch(&ctx, "no_such", &[]).is_none());
    }
}
