//! 方法白名单：逐字复刻 app/remote_server.py 的 READ_METHODS / WRITE_METHODS /
//! ALLOWED_METHODS（L40-63）。安全边界：只列不涉及窗口/原生/网络/进程的方法。
//! 阶段 6 桥接必须保留这个边界，避免手机端能力扩张。

/// 只读方法（精确对齐 remote_server.READ_METHODS）。
pub const READ_METHODS: &[&str] = &[
    "get_app_info", "get_stats", "get_versions", "get_work_meta",
    "get_continue_watching", "get_completed", "get_history", "get_watched_list",
    "get_media_files", "get_media_files_page", "get_media_tree", "get_poster_wall",
    "get_directories", "get_watchlist", "watchlist_preview", "get_last_scan",
    "get_watch_stats", "get_watch_calendar", "get_continue_row",
    "cover_data_uris", "cover_status", "cover_is_manual",
    "get_settings", "everything_capabilities", "process_status", "snapshot_status",
    "find_subtitles", "get_episode_review",
];

/// 写方法（精确对齐 remote_server.WRITE_METHODS）。
pub const WRITE_METHODS: &[&str] = &[
    "update_watched", "rename_work", "set_watched_season", "set_episode",
    "mark_watched", "mark_unwatched", "reset_progress", "batch_mark",
    "dismiss_continue_watching", "delete_history_session",
    "delete_watched", "clean_watched_list", "sync_watched_from_history",
    "sync_watched_auto", "watchlist_move", "watchlist_top",
    "watchlist_set_downloaded", "watchlist_import", "watchlist_add",
    "watchlist_rename", "watchlist_remove", "save_work_meta",
    "clear_cover",  // set_cover 走 datauri，体积大且是写盘，PWA 首版不开
    "set_theme",
];

pub fn is_read(name: &str) -> bool {
    READ_METHODS.contains(&name)
}

pub fn is_write(name: &str) -> bool {
    WRITE_METHODS.contains(&name)
}

/// ALLOWED_METHODS = READ | WRITE。
pub fn is_allowed(name: &str) -> bool {
    is_read(name) || is_write(name)
}

/// 排序后的完整白名单（供 parity 逐项对拍，消除集合顺序差异）。
pub fn all_sorted() -> Vec<String> {
    let mut v: Vec<String> = READ_METHODS.iter().chain(WRITE_METHODS.iter())
        .map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// 不在白名单内的高风险方法探测（应一律拒绝）。
/// 这些是前端 app.js 用到但 PWA 明确不开放的方法。
pub const DENIED_SAMPLES: &[&str] = &[
    "set_cover", "play_file", "play_embedded", "player_control", "delete_local_files",
    "start_daemon", "stop_daemon", "choose_import_file", "choose_image_file",
    "open_url", "web_search", "everything_open", "obsidian_sync", "import_backup",
    "export_backup", "scan_now", "add_directory", "rename_work_extra", "", "get_stats ",
];
