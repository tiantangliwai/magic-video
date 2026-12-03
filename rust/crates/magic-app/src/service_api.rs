//! Api 只读方法批量接入（任务 57）：直接调用 magic-service 的纯 Rust 实现，
//! 不经 Python/.pyd。对齐 app/api.py 的参数默认值与返回体包装。

use magic_blacklist::build_state;
use magic_blacklist::State as BlacklistState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

/// 一次请求的 DB 快照：黑名单状态 + 标题语言偏好 + 当前时间。
pub struct DbCtx {
    pub path: String,
    pub state: BlacklistState,
    pub pref: String,
    pub now: String,
}

impl DbCtx {
    pub fn new(data_dir: &PathBuf) -> Self {
        let path = data_dir.join("library.db").to_string_lossy().to_string();
        // 一次连接读回全部 settings：旧实现为 4 个 key 各开一次 SQLite 连接，
        // 每次 dispatch 都要付 4 次 connect + PRAGMA 开销，是页面切换慢的放大项。
        let defaults: HashMap<String, Value> = HashMap::new();
        let settings = magic_db::all_settings(&path, &defaults).unwrap_or_default();
        let gs = |k: &str| -> String {
            settings.get(k)
                .map(|v| match v { Value::String(s) => s.clone(), _ => v.to_string() })
                .unwrap_or_default()
        };
        let state = build_state(&gs("video_blacklist"), &gs("video_blacklist_paths"), &gs("blacklist_enabled"));
        let pref = {
            let p = gs("title_lang_pref");
            if p.is_empty() { "cn".to_string() } else { p }
        };
        Self { path, state, pref, now: magic_db::now() }
    }
}

fn arr(args: &[Value], idx: usize) -> Vec<Value> {
    args.get(idx).and_then(|v| v.as_array()).cloned().unwrap_or_default()
}
fn str_arg(args: &[Value], idx: usize, default: &str) -> String {
    args.get(idx).and_then(|v| v.as_str()).unwrap_or(default).to_string()
}
fn int_arg(args: &[Value], idx: usize, default: i64) -> i64 {
    args.get(idx).and_then(|v| v.as_i64()).unwrap_or(default)
}
fn obj_arg(args: &[Value], idx: usize) -> Value {
    args.get(idx).cloned().unwrap_or_else(|| json!({}))
}

/// magic-db rows → Vec<Value>（magic-db 返回 HashMap 行）。
fn db_rows(path: &str, sql: &str, params: &[Value]) -> Vec<Value> {
    magic_db::rows(path, sql, params).unwrap_or_default()
        .into_iter()
        .map(|m| serde_json::to_value(m).unwrap_or_else(|_| json!({})))
        .collect()
}

/// Python `_directory_options()`：扫描目录列表。
fn directory_options(ctx: &DbCtx) -> Value {
    json!(db_rows(&ctx.path,
        "SELECT id, path, file_count AS files FROM directories ORDER BY id", &[]))
}

/// Python `_matched_count()`：已识别中文名的媒体文件数。
fn matched_count(ctx: &DbCtx) -> i64 {
    magic_db::scalar(&ctx.path,
        "SELECT COUNT(*) FROM media_files WHERE title_cn IS NOT NULL AND title_cn <> ''", &[])
        .ok().and_then(|v| v.as_i64()).unwrap_or(0)
}

/// Python `Api._work_labels()`：用户自定义作品名映射（settings.work_labels）。
fn work_labels(ctx: &DbCtx) -> std::collections::HashMap<String, String> {
    let empty = std::collections::HashMap::new();
    let raw = magic_db::get_setting(&ctx.path, "work_labels", None, &empty)
        .ok().flatten().unwrap_or_default();
    serde_json::from_str::<std::collections::HashMap<String, String>>(&raw)
        .unwrap_or_default()
}

/// Python `_version_index()`：同 (作品,季,集) 的多文件版本索引。
/// 只查当前页出现的标题：旧实现每次都把 2000+ 行全捞出来再建索引，
/// 是媒体库平铺页几百毫秒的主要来源。
fn version_index(ctx: &DbCtx, titles: &[String]) -> std::collections::HashMap<(String, i64, i64), Vec<Value>> {
    let mut sql = String::from(concat!(
        "SELECT COALESCE(NULLIF(TRIM(COALESCE(title_cn, title_guess)), ''), filename) AS t, ",
        "COALESCE(season_no, 0) AS s, episode_no AS e, id, filename ",
        "FROM media_files WHERE COALESCE(deleted_at, '') = '' AND episode_no IS NOT NULL"));
    let mut params: Vec<Value> = Vec::new();
    if !titles.is_empty() {
        let marks = vec!["?"; titles.len()].join(",");
        sql.push_str(&format!(
            " AND (title_cn IN ({m}) OR title_guess IN ({m}) OR filename IN ({m}))", m = marks));
        for _ in 0..3 {
            params.extend(titles.iter().cloned().map(Value::String));
        }
    }
    sql.push_str(" ORDER BY COALESCE(size, 0) DESC, id");
    let rows = db_rows(&ctx.path, &sql, &params);
    let mut idx: std::collections::HashMap<(String, i64, i64), Vec<Value>> = std::collections::HashMap::new();
    for r in rows {
        let t = r.get("t").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let s = r.get("s").and_then(|v| v.as_i64()).unwrap_or(0);
        let e = match r.get("e").and_then(|v| v.as_i64()) { Some(e) => e, None => continue };
        idx.entry((t, s, e)).or_default().push(json!({
            "file_id": r.get("id").cloned().unwrap_or(Value::Null),
            "filename": r.get("filename").cloned().unwrap_or(Value::Null),
        }));
    }
    idx.retain(|_, v| v.len() > 1);
    idx
}

/// 给平铺行补 versions（对齐 `_attach_versions`）。
fn attach_versions(ctx: &DbCtx, rows: &mut [Value]) {
    let mut titles = std::collections::HashSet::new();
    for row in rows.iter() {
        if let Some(t) = ["title_cn", "title_guess", "filename"].iter()
            .find_map(|k| row.get(*k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()))
        {
            titles.insert(t.to_string());
        }
    }
    let titles: Vec<String> = titles.into_iter().collect();
    let idx = version_index(ctx, &titles);
    if idx.is_empty() { return; }
    for row in rows.iter_mut() {
        let ep = match row.get("episode_no").and_then(|v| v.as_i64()) { Some(e) => e, None => continue };
        let title = ["title_cn", "title_guess", "filename"].iter()
            .find_map(|k| row.get(*k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("").to_string();
        if title.is_empty() { continue; }
        let s = row.get("season_no").and_then(|v| v.as_i64()).unwrap_or(0);
        if let Some(versions) = idx.get(&(title, s, ep)) {
            if versions.len() > 1 {
                if let Some(obj) = row.as_object_mut() {
                    obj.insert("versions".into(), json!(versions));
                }
            }
        }
    }
}

/// Python `_work_titles_from_tree`：file_id → 作品名（series 树分组 label）。
fn work_titles_from_tree(tree: &Value) -> std::collections::HashMap<i64, String> {
    let mut map = std::collections::HashMap::new();
    let groups = match tree.get("groups").and_then(|v| v.as_array()) { Some(g) => g, None => return map };
    for group in groups {
        let label = group.get("label").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if label.is_empty() { continue; }
        let mut nodes = vec![group.clone()];
        if let Some(children) = group.get("children").and_then(|v| v.as_array()) {
            nodes.extend(children.iter().cloned());
        }
        for node in &nodes {
            if let Some(files) = node.get("files").and_then(|v| v.as_array()) {
                for f in files {
                    // 树节点的 file id 字段名是 `id`（非 file_id）。
                    if let Some(fid) = f.get("id").and_then(|v| v.as_i64()) {
                        map.entry(fid).or_insert_with(|| label.clone());
                    }
                }
            }
        }
    }
    map
}

/// 给进度行补 work_title（对齐 `_attach_work_titles`，只补缺失字段）。
fn attach_work_titles(rows: &mut [Value], mapping: &std::collections::HashMap<i64, String>) {
    for row in rows.iter_mut() {
        let has = row.get("work_title").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
        if has { continue; }
        let fid = match row.get("file_id").and_then(|v| v.as_i64()) { Some(f) => f, None => continue };
        if let Some(label) = mapping.get(&fid) {
            if let Some(obj) = row.as_object_mut() { obj.insert("work_title".into(), json!(label)); }
        }
    }
}

/// 完整 series 树：magic-service 主体行 → magic-tree.build_tree → 补齐元数据。
pub fn build_series_tree(ctx: &DbCtx) -> Value {
    let opt = json!({"mode": "series"});
    let rows = magic_service::media_tree_rows(&ctx.path, &opt, &ctx.pref, &ctx.state, None);
    let row_values: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
    let tree_rows: Vec<magic_tree::Row> = row_values.iter().map(magic_tree::Row::from_json).collect();
    let dirs: Vec<magic_tree::Directory> = db_rows(&ctx.path,
        "SELECT id, path, file_count AS files FROM directories ORDER BY id", &[])
        .iter().map(magic_tree::Directory::from_json).collect();
    let labels = work_labels(ctx);
    let mut tree = magic_tree::build_tree(&tree_rows, "series", &dirs, &labels);
    // 黑名单二次剪枝（分组标题）
    if let Some(groups) = tree.get("groups").and_then(|v| v.as_array()).cloned() {
        let kept = prune_blacklisted_groups(groups, &ctx.state);
        if let Some(obj) = tree.as_object_mut() { obj.insert("groups".into(), json!(kept)); }
    }
    let total_all = magic_db::scalar(&ctx.path, "SELECT COUNT(*) FROM media_files", &[])
        .ok().and_then(|v| v.as_i64()).unwrap_or(0);
    if let Some(obj) = tree.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        obj.insert("total_all".into(), json!(total_all));
        obj.insert("matched".into(), json!(matched_count(ctx)));
        obj.insert("directories".into(), directory_options(ctx));
    }
    tree
}

/// 带缓存的剧集树：首建约 2.5 秒，首页/继续观看/已看完/剧集墙都会用到。
/// 缓存键只认数据指纹（不看 mtime），20 秒内复用；守护写播放进度不会击穿。
pub fn build_series_tree_cached(ctx: &DbCtx) -> Value {
    let fp = super::wall_cache::fingerprint(&ctx.path);
    if let Some(v) = super::wall_cache::get("series_tree", &fp, &ctx.path) {
        return v;
    }
    let v = build_series_tree(ctx);
    super::wall_cache::put(&ctx.path, &fp, "series_tree", &v);
    v
}

/// Python `_prune_blacklisted_groups`：按分组标题再筛一次黑名单。
fn prune_blacklisted_groups(groups: Vec<Value>, state: &BlacklistState) -> Vec<Value> {
    if !state.active() { return groups; }
    groups.into_iter().filter(|g| {
        let mut titles = Vec::new();
        if let Some(t) = g.get("label").and_then(|v| v.as_str()) { titles.push(t); }
        if let Some(children) = g.get("children").and_then(|v| v.as_array()) {
            for c in children {
                if let Some(t) = c.get("label").and_then(|v| v.as_str()) { titles.push(t); }
            }
        }
        let refs: Vec<&str> = titles.iter().map(|s| *s).collect();
        !magic_blacklist::hit(&refs, state)
    }).collect()
}

/// 路由：返回 Some((ok, value)) 表示已处理，None 表示非本模块负责。
pub fn dispatch(ctx: &DbCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    let v = match name {
        "get_stats" => magic_service::get_stats(&ctx.path, &ctx.state),
        "get_versions" => magic_service::get_versions(&ctx.path, int_arg(args, 0, 0)),
        "get_work_meta" => magic_service::get_work_meta(&ctx.path, &arr(args, 0)),
        "get_history" => magic_service::get_history(&ctx.path, int_arg(args, 0, 100), &ctx.pref, &ctx.state),
        "get_watch_stats" => magic_service::get_watch_stats(&ctx.path, int_arg(args, 0, 30), &ctx.pref, &ctx.state, &ctx.now),
        "get_watch_calendar" => magic_service::get_watch_calendar(&ctx.path, &str_arg(args, 0, ""), &ctx.pref, &ctx.state, &ctx.now),
        "get_episode_review" => magic_service::get_episode_review(&ctx.path, int_arg(args, 0, 200), &ctx.pref, &ctx.state),
        "get_watched_list" => magic_service::get_watched_list(&ctx.path, int_arg(args, 0, 500), &str_arg(args, 1, ""), &ctx.state),
        "get_settings" => {
            let mut settings = magic_db::all_settings(&ctx.path, &std::collections::HashMap::new())
                .unwrap_or_default();
            let token = settings.get("remote_token").and_then(|v| v.as_str()).unwrap_or("").to_string();
            settings.insert("remote_token".into(), json!(if token.is_empty() { "" } else { "********" }));
            settings.insert("remote_token_set".into(), json!(!token.is_empty()));
            let exe = std::env::current_exe().unwrap_or_default();
            let cmd = magic_native::runtime::autostart_command(true, &exe.to_string_lossy(), "", "");
            let st = magic_native::win32::registry::status_result(&cmd);
            settings.insert("autostart_enabled".into(),
                st.get("enabled").cloned().unwrap_or(json!(false)));
            settings.insert("autostart_command".into(),
                st.get("command").cloned().unwrap_or(Value::Null));
            let pot = settings.get("potplayer_path").and_then(|v| v.as_str()).unwrap_or("");
            settings.insert("potplayer_exists".into(),
                json!(!pot.is_empty() && std::path::Path::new(pot).is_file()));
            settings.insert("db_path".into(), json!(ctx.path));
            json!({"ok": true, "settings": settings})
        }
        "get_directories" => magic_service::get_directories(&ctx.path),
        "get_watchlist" => {
            let keyword = str_arg(args, 0, "");
            let fp = super::wall_cache::fingerprint(&ctx.path);
            let key = format!("watchlist|{}|{}", keyword, fp);
            if let Some(v) = super::wall_cache::get("watchlist", &fp, &key) { v } else {
                let media = magic_watchlist::media_haystacks(&ctx.path, &ctx.state, &std::collections::HashMap::new())
                    .unwrap_or_default();
                let v = magic_watchlist::items(&ctx.path, &keyword, &media, &std::collections::HashMap::new())
                    .unwrap_or_else(|e| json!({"ok": false, "error": e}));
                super::wall_cache::put(&key, &fp, "watchlist", &v);
                v
            }
        }
        "scrape_cache_stats" => magic_service::scrape_cache_stats(&ctx.path, &ctx.now),
        "get_media_files" => magic_service::get_media_files(&ctx.path, &str_arg(args, 0, ""), int_arg(args, 1, 300), &ctx.pref, &ctx.state),
        "get_completed" => {
            let mut rows = magic_service::get_completed(&ctx.path, int_arg(args, 0, 50), &ctx.pref, &ctx.state);
            if let Some(arr) = rows.as_array_mut() {
                let tree = build_series_tree_cached(ctx);
                let mapping = work_titles_from_tree(&tree);
                attach_work_titles(arr, &mapping);
            }
            rows
        }
        "get_media_files_page" => {
            let opt = obj_arg(args, 0);
            let page = opt.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1);
            let size = opt.get("page_size").and_then(|v| v.as_i64()).unwrap_or(200);
            let mut result = magic_service::media_files_page_rows(&ctx.path, &opt, &ctx.pref, &ctx.state, page, size, None);
            if let Some(obj) = result.as_object_mut() {
                if let Some(rows) = obj.get_mut("rows").and_then(|v| v.as_array_mut()) { attach_versions(ctx, rows); }
                obj.insert("ok".into(), json!(true));
                obj.insert("matched".into(), json!(matched_count(ctx)));
                obj.insert("directories".into(), directory_options(ctx));
            }
            result
        }
        "get_media_tree" => build_series_tree_cached(ctx),
        "get_continue_watching" => {
            let size = int_arg(args, 0, 50).max(1);
            let mut rows = magic_service::get_continue_watching_rows(&ctx.path, size, &ctx.pref, &ctx.state);
            if let Some(arr) = rows.as_array_mut() {
                let tree = build_series_tree_cached(ctx);
                let mapping = work_titles_from_tree(&tree);
                attach_work_titles(arr, &mapping);
            }
            rows
        }
        _ => return None,
    };
    // magic-service 返回体已带 ok 字段（对齐 Python），dispatch 的 ok 取其 ok 值。
    let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(true);
    Some((ok, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctx_defaults() {
        let ctx = DbCtx::new(&PathBuf::from("D:/nonexistent"));
        assert_eq!(ctx.pref, "cn");
        assert!(!ctx.state.active());
        assert!(ctx.now.len() >= 10);
    }

    #[test]
    fn dispatch_unknown() {
        let ctx = DbCtx::new(&PathBuf::from("D:/nonexistent"));
        assert!(dispatch(&ctx, "no_such", &[]).is_none());
    }
}
