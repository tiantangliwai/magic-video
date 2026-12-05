//! 本地性能探针（仅测试编译）：在 data/_test 的临时副本上逐接口计时。
//! 绝不读写正库；每次运行结束删除临时目录。

use crate::api::Api;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct TempDb(PathBuf);

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    let _ = fs::create_dir_all(dst);
    if let Ok(rd) = fs::read_dir(src) {
        for entry in rd.flatten() {
            let to = dst.join(entry.file_name());
            if entry.path().is_dir() {
                copy_dir(&entry.path(), &to);
            } else {
                let _ = fs::copy(entry.path(), to);
            }
        }
    }
}

fn measure(api: &Api, label: &str, name: &str, args: &[Value]) -> Value {
    let started = Instant::now();
    let (ok, value) = api.dispatch(name, args);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let bytes = serde_json::to_string(&value).map(|s| s.len()).unwrap_or(0);
    println!("{:<30} {:>9.2} ms  ok={:<5} bytes={}", label, ms, ok, bytes);
    std::hint::black_box(ok);
    std::hint::black_box(&value);
    value
}

#[test]
fn page_apis_are_fast_on_test_db() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let source = root.join("data/_test");
    assert!(source.join("library.db").is_file(),
        "缺少隔离测试库：{}", source.display());

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let data_dir = std::env::temp_dir().join(format!("magic-video-perf-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&data_dir).unwrap();
    let _guard = TempDb(data_dir.clone());
    fs::copy(source.join("library.db"), data_dir.join("library.db")).unwrap();
    copy_dir(&source.join("covers"), &data_dir.join("covers"));
    copy_dir(&source.join("thumbs"), &data_dir.join("thumbs"));

    let boot = Instant::now();
    let api = Api::new(root, data_dir);
    println!("Api::new (cold init)           {:>9.2} ms", boot.elapsed().as_secs_f64() * 1000.0);

    println!("\n-- 启动 / 首页 --");
    measure(&api, "get_app_info", "get_app_info", &[]);
    measure(&api, "get_stats", "get_stats", &[]);
    measure(&api, "get_continue_watching", "get_continue_watching", &[json!(100)]);
    measure(&api, "get_continue_watching (warm)", "get_continue_watching", &[json!(100)]);
    measure(&api, "get_player_status", "get_player_status", &[]);

    println!("\n-- 继续观看 / 历史 --");
    measure(&api, "get_completed", "get_completed", &[json!(20)]);
    measure(&api, "get_completed (warm)", "get_completed", &[json!(20)]);
    measure(&api, "get_history", "get_history", &[json!(200)]);

    println!("\n-- 媒体库 --");
    measure(&api, "get_directories", "get_directories", &[]);
    let file_opt = json!({
        "keyword": "", "page": 1, "page_size": 200,
        "directory_id": 0, "match_state": "", "sort": "newest",
        "view_mode": "flat", "mode_touched": false, "editMode": false,
    });
    measure(&api, "get_media_files_page", "get_media_files_page", &[file_opt]);
    let tree_opt = json!({
        "keyword": "", "page": 1, "page_size": 200,
        "directory_id": 0, "match_state": "", "sort": "newest",
        "view_mode": "series", "mode_touched": false, "editMode": false,
    });
    measure(&api, "get_media_tree", "get_media_tree", &[tree_opt.clone()]);
    measure(&api, "get_media_tree (warm)", "get_media_tree", &[tree_opt]);

    println!("\n-- 剧集墙 / 封面 --");
    let poster = measure(&api, "get_poster_wall", "get_poster_wall", &[json!({
        "keyword": "", "source": "all", "match_state": "",
    })]);
    measure(&api, "get_poster_wall (warm)", "get_poster_wall", &[json!({
        "keyword": "", "source": "all", "match_state": "",
    })]);
    measure(&api, "get_work_meta", "get_work_meta", &[json!([])]);
    let titles: Vec<Value> = poster.get("covers")
        .and_then(|v| v.as_object())
        .map(|m| m.keys().take(40).map(|k| json!(k)).collect())
        .unwrap_or_default();
    if !titles.is_empty() {
        measure(&api, "cover_data_uris x40", "cover_data_uris", &[json!(titles)]);
        measure(&api, "cover_data_uris x40 (warm)", "cover_data_uris", &[json!(titles)]);
    }

    println!("\n-- 看过的 / 追剧列表 --");
    measure(&api, "get_watched_list", "get_watched_list", &[json!(0)]);
    measure(&api, "sync_watched_auto (cold)", "sync_watched_auto", &[]);
    measure(&api, "sync_watched_auto (throttled)", "sync_watched_auto", &[]);
    measure(&api, "watched_folders", "watched_folders", &[]);
    measure(&api, "get_watchlist", "get_watchlist", &[json!("")]);

    println!("\n-- 导入 / 扫描 --");
    measure(&api, "dictionary_status", "dictionary_status", &[]);
    measure(&api, "get_episode_review", "get_episode_review", &[json!(200)]);
    measure(&api, "get_last_scan", "get_last_scan", &[]);

    println!("\n-- 设置 / 报告 / 后台 / 快搜 --");
    measure(&api, "get_settings", "get_settings", &[]);
    measure(&api, "get_watch_stats", "get_watch_stats", &[json!(30)]);
    measure(&api, "get_watch_calendar", "get_watch_calendar", &[json!("")]);
    measure(&api, "process_status", "process_status", &[]);
    measure(&api, "daemon_running", "daemon_running", &[]);
    measure(&api, "everything_capabilities", "everything_capabilities", &[]);
}

/// 细分 Api::new 冷启动各步骤耗时（仅诊断，默认不随增量跑）。
/// 在 data/_test 的临时副本上运行，结束删除；绝不碰正库。
#[test]
#[ignore]
fn init_breakdown_on_test_db() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let source = root.join("data/_test");
    assert!(source.join("library.db").is_file(), "缺少隔离测试库");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let data_dir = std::env::temp_dir().join(format!("magic-video-init-breakdown-{stamp}"));
    fs::create_dir_all(&data_dir).unwrap();
    let _guard = TempDb(data_dir.clone());
    fs::copy(source.join("library.db"), data_dir.join("library.db")).unwrap();
    let db = data_dir.join("library.db").to_string_lossy().to_string();

    macro_rules! step {
        ($label:expr, $body:expr) => {{
            let t = Instant::now();
            let _ = $body;
            println!("{:<30} {:>9.2} ms", $label, t.elapsed().as_secs_f64() * 1000.0);
        }};
    }

    step!("init_db", magic_db::init_db(&db, &crate::config::defaults()));
    let ictx = crate::import_api::ImportCtx::new(&root, &data_dir);
    step!("ensure_builtin_loaded", crate::import_api::ensure_builtin_loaded(&ictx));
    let dbctx = crate::service_api::DbCtx::new(&data_dir);
    step!("build_series_tree_cached", crate::service_api::build_series_tree_cached(&dbctx));
    step!("get_watchlist", crate::service_api::dispatch(&dbctx, "get_watchlist", &[json!("")]));
    let mctx = crate::misc_api::MiscCtx::new(&data_dir);
    step!("watched_folders", crate::misc_api::dispatch(&mctx, "watched_folders", &[]));
    let pctx = crate::poster_api::PosterCtx::new(&data_dir, &root);
    step!("get_poster_wall", crate::poster_api::dispatch(
        &pctx, "get_poster_wall", &[json!({"keyword": "", "source": "all", "match_state": ""})],
    ));
}

/// 并行预热收益实测：三路独立聚合 + 剧集墙等树，对比串行总耗时。
/// 在 data/_test 临时副本上跑，结束自动删除；绝不碰正库。
#[test]
#[ignore]
fn parallel_prewarm_critical_path_on_test_db() {
    use std::thread;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let source = root.join("data/_test");
    assert!(source.join("library.db").is_file(), "缺少隔离测试库");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let data_dir = std::env::temp_dir().join(format!("magic-video-parwarm-{stamp}"));
    fs::create_dir_all(&data_dir).unwrap();
    let _guard = TempDb(data_dir.clone());
    fs::copy(source.join("library.db"), data_dir.join("library.db")).unwrap();

    let started = Instant::now();
    let d_tree = data_dir.clone();
    let h_tree = thread::spawn(move || {
        let dbctx = crate::service_api::DbCtx::new(&d_tree);
        let _ = crate::service_api::build_series_tree_cached(&dbctx);
    });
    let d_watch = data_dir.clone();
    let h_watch = thread::spawn(move || {
        let dbctx = crate::service_api::DbCtx::new(&d_watch);
        let _ = crate::service_api::dispatch(&dbctx, "get_watchlist", &[json!("")]);
    });
    let d_misc = data_dir.clone();
    let h_misc = thread::spawn(move || {
        let mctx = crate::misc_api::MiscCtx::new(&d_misc);
        let _ = crate::misc_api::dispatch(&mctx, "watched_folders", &[]);
    });
    let _ = h_tree.join();
    let parallel_3 = started.elapsed().as_secs_f64() * 1000.0;
    println!("{:<30} {:>9.2} ms", "三路并行(树/追剧/看过)", parallel_3);

    let pctx = crate::poster_api::PosterCtx::new(&data_dir, &root);
    let wall_start = Instant::now();
    let _ = crate::poster_api::dispatch(
        &pctx, "get_poster_wall", &[json!({"keyword": "", "source": "all", "match_state": ""})],
    );
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
    println!("{:<30} {:>9.2} ms", "剧集墙(树已缓存)", wall_ms);
    println!("{:<30} {:>9.2} ms", "关键路径合计", parallel_3 + wall_ms);
    let _ = h_watch.join();
    let _ = h_misc.join();
}

/// 上一集/下一集真链回归：对测试库实跑 player_adjacent，锁定相邻集 file_id。
/// 静态契约只能检查 API 名，mock 浏览器会把假结果当成通过；这里跑真实 Rust 逻辑，
/// 防止「按钮点了没用」再次回归。在 data/_test 临时副本上运行，结束删除；绝不碰正库。
#[test]
fn player_adjacent_returns_neighbours_on_test_db() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let source = root.join("data/_test");
    assert!(source.join("library.db").is_file(), "缺少隔离测试库");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let data_dir = std::env::temp_dir().join(format!("magic-video-adjacent-{stamp}"));
    fs::create_dir_all(&data_dir).unwrap();
    let _guard = TempDb(data_dir.clone());
    fs::copy(source.join("library.db"), data_dir.join("library.db")).unwrap();

    let mctx = crate::misc_api::MiscCtx::new(&data_dir);
    let neighbour = |fid: i64, dir: &str| -> Value {
        let got = crate::misc_api::dispatch(&mctx, "player_adjacent", &[json!(fid), json!(dir)]);
        let (ok, value) = got.expect("player_adjacent 必须被 misc dispatch 注册");
        assert!(ok, "player_adjacent({fid}, {dir}) 应成功：{value}");
        assert_eq!(value.get("ok").and_then(|v| v.as_bool()), Some(true), "{value}");
        value
    };
    // 测试库 id 5..=12 是同一部剧的连续 12 集（title_guess 带 [01][02]…）。
    assert_eq!(neighbour(5, "next").get("file_id").and_then(|v| v.as_i64()), Some(6));
    assert_eq!(neighbour(6, "prev").get("file_id").and_then(|v| v.as_i64()), Some(5));
    assert_eq!(neighbour(6, "next").get("file_id").and_then(|v| v.as_i64()), Some(7));
    assert_eq!(neighbour(10, "next").get("file_id").and_then(|v| v.as_i64()), Some(11));
}
