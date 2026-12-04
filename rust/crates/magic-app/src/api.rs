//! JS bridge 的 Api：复刻 app/api.py 暴露给前端的方法契约。
//! 采用逐批迁移：已实现的方法走具体 handler，未实现的返回结构化错误（不静默）。

#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

/// 主题切换回调：由 main.rs 注入，把 DWM 写入 marshal 到事件循环线程。
pub type ThemeSink = Arc<dyn Fn(bool) + Send + Sync>;

pub struct Api {
    version: String,
    resource_dir: PathBuf,
    data_dir: PathBuf,
    theme_sink: Option<ThemeSink>,
    /// 自动同步节流时钟必须跨请求复用；每次 dispatch 都 new 一个会让 8 秒节流形同虚设。
    sync_ctx: super::sync_api::SyncCtx,
    /// 进程内本地 HTTP 回环地址；非空时封面返回同源短 URL，不让 base64 过 IPC。
    thumb_http_base: String,
}

impl Api {
    pub fn new(resource_dir: PathBuf, data_dir: PathBuf) -> Self {
        // 对齐 app/api.py::Api.__init__：先 init_db，再预热内置词典。
        // 原实现漏了这一步，首次启动的 GUI 不会建库、dictionary_status 也拿不到词典。
        let db_path = data_dir.join("library.db").to_string_lossy().to_string();
        let _ = magic_db::init_db(&db_path, &super::config::defaults());
        let ictx = super::import_api::ImportCtx::new(&resource_dir, &data_dir);
        super::import_api::ensure_builtin_loaded(&ictx);
        // 首屏预热全部移到后台线程：这 4 项冷构建合计约 7.4 秒，若同步跑在窗口
        // 创建前会让用户对着空白窗口等 7 秒。现在 Api::new 只留 init_db + 词典
        // （约 40ms），窗口立即建好并进入事件循环，聚合在后台填缓存。
        // 依赖约束：get_poster_wall 内部调 build_series_tree_cached，必须与剧集树
        // 串行（否则树被构建两遍，且两次缓存写竞争）。其余三项彼此独立，三路并行。
        let sync_ctx = super::sync_api::SyncCtx::new(&data_dir);
        let api = Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            resource_dir,
            data_dir,
            theme_sink: None,
            sync_ctx,
            thumb_http_base: String::new(),
        };
        // 后台预热聚合：测试里跳过，避免临时库提前回收。
        #[cfg(not(test))]
        {
            let data_dir = api.data_dir.clone();
            let resource_dir = api.resource_dir.clone();
            std::thread::spawn(move || {
                // 三路并行：剧集树 / 追剧列表 / 看过目录彼此独立，各自只读 SQLite
                // （WAL 模式允许并发读），按实测关键路径由 7.4s 降到约 3.1s。
                let d_tree = data_dir.clone();
                let h_tree = std::thread::spawn(move || {
                    let dbctx = super::service_api::DbCtx::new(&d_tree);
                    let _ = super::service_api::build_series_tree_cached(&dbctx);
                });
                let d_watch = data_dir.clone();
                let h_watch = std::thread::spawn(move || {
                    let dbctx = super::service_api::DbCtx::new(&d_watch);
                    let _ = super::service_api::dispatch(&dbctx, "get_watchlist", &[json!("")]);
                });
                let d_misc = data_dir.clone();
                let h_misc = std::thread::spawn(move || {
                    let mctx = super::misc_api::MiscCtx::new(&d_misc);
                    let _ = super::misc_api::dispatch(&mctx, "watched_folders", &[]);
                });

                // 剧集墙依赖剧集树：必须等树构建入库后再跑，否则内部
                // build_series_tree_cached 会重复构建一次（白白多花 3 秒）。
                let _ = h_tree.join();
                let pctx = super::poster_api::PosterCtx::new(&data_dir, &resource_dir);
                let wall = super::poster_api::dispatch(&pctx, "get_poster_wall", &[json!({
                    "keyword": "", "source": "all", "match_state": "",
                })]).map(|(_, v)| v).unwrap_or(Value::Null);

                // 缩略图预热接在剧集墙之后（需要墙返回的封面标题）。base_url 留空
                // 只预热磁盘缩略图，不占 WebView UI；GUI dispatch 再注入 HTTP 短 URL。
                let cover_titles: Vec<String> = wall.get("covers").and_then(|v| v.as_object())
                    .map(|m| m.keys().cloned().collect()).unwrap_or_default();
                if !cover_titles.is_empty() {
                    let db = data_dir.join("library.db").to_string_lossy().to_string();
                    let _ = super::cover_api::data_uris(
                        &cover_titles, &db,
                        &data_dir.join("covers"),
                        &resource_dir.join("assets").join("covers"),
                        &data_dir,
                        "",
                    );
                }
                let _ = h_watch.join();
                let _ = h_misc.join();
            });
        }
        api
    }

    pub fn with_theme_sink(mut self, sink: ThemeSink) -> Self {
        self.theme_sink = Some(sink);
        self
    }

    pub fn with_thumb_http_base(mut self, base_url: String) -> Self {
        self.thumb_http_base = base_url;
        self
    }

    /// 路由入口：返回 (ok, value)。value 在 ok=false 时是错误字符串/错误体。
    pub fn dispatch(&self, name: &str, args: &[Value]) -> (bool, Value) {
        // 只读方法：直接调用 magic-service 纯 Rust 实现（不经 .pyd）。
        let ctx = super::service_api::DbCtx::new(&self.data_dir);
        if let Some(result) = super::service_api::dispatch(&ctx, name, args) {
            return result;
        }
        // 写方法：watchlist CRUD 等。
        let wctx = super::write_api::WriteCtx::new(&self.data_dir);
        if let Some(result) = super::write_api::dispatch(&wctx, name, args) {
            return result;
        }
        // 系统/播放器方法。
        let sctx = super::system_api::SystemCtx::new(&self.resource_dir, &self.data_dir);
        if let Some(result) = super::system_api::dispatch(&sctx, name, args) {
            return result;
        }
        // 导入 / 词典 / 清单清洗（纯 DB + 字符串，零 Python）。
        let ictx = super::import_api::ImportCtx::new(&self.resource_dir, &self.data_dir);
        if let Some(result) = super::import_api::dispatch(&ictx, name, args) {
            return result;
        }
        // 杂项 DB/IO 方法：体检 / 软忽略 / 备份列表 / 看过的目录。
        let mctx = super::misc_api::MiscCtx::new(&self.data_dir);
        if let Some(result) = super::misc_api::dispatch(&mctx, name, args) {
            return result;
        }
        // 目录 / 重定位 / 全量备份。
        let ioctx = super::io_api::IoCtx::new(&self.data_dir);
        if let Some(result) = super::io_api::dispatch(&ioctx, name, args) {
            return result;
        }
        // Everything 快速检索。
        let ectx = super::everything_api::EverythingCtx::new(&self.data_dir);
        if let Some(result) = super::everything_api::dispatch(&ectx, name, args) {
            return result;
        }
        // 剧集墙卡片聚合。
        let pctx = super::poster_api::PosterCtx::new(&self.data_dir, &self.resource_dir);
        if let Some(result) = super::poster_api::dispatch(&pctx, name, args) {
            return result;
        }
        // 看过的列表 ← 播放记录同步（复用同一个节流时钟，避免每次切页都全量扫进度）。
        if let Some(result) = super::sync_api::dispatch(&self.sync_ctx, name, args) {
            return result;
        }
        match name {
            "get_app_info" => self.get_app_info(args),
            "get_settings" => self.get_settings(args),
            "set_theme" => self.set_theme(args),
            "sync_native_theme" => self.sync_native_theme(args),
            "autostart_status" => self.autostart_status(args),
            "player_bindings" => self.player_bindings(args),
            "player_speed" => self.player_speed(args),
            "player_control" => self.player_control(args),
            "play_file" | "play_external" => self.play_file(args),
            "play_embedded" => self.play_embedded(args),
            "play_embedded_path" => self.play_embedded_path(args),
            "embed_status" => self.embed_status(args),
            "embed_sync" => self.embed_sync(args),
            "embed_stop" => self.embed_stop(args),
            "open_bluetooth_settings" => self.open_bluetooth_settings(args),
            "daemon_running" => self.daemon_running(args),
            "process_status" => self.process_status(),
            // Python 版返回内存里的 _last_scan（仅本次会话扫描后才有）。Rust 扫描在独立
            // 进程执行，主窗口不持有该结果；返回 null 让前端跳过「上次扫描」提示即可。
            "get_last_scan" => (true, Value::Null),
            "start_daemon" => self.start_daemon(args),
            "stop_daemon" => self.stop_daemon(args),
            "ensure_daemon_auto_start" => self.ensure_daemon_auto_start(args),
            "cover_data_uris" => self.cover_data_uris(args),
            "cover_is_manual" => self.cover_is_manual(args),
            "cover_status" => self.cover_status(args),
            "set_cover" => self.set_cover(args),
            "clear_cover" => self.clear_cover(args),
            other => (false, Value::String(format!("未实现的方法：{}", other))),
        }
    }

    fn get_app_info(&self, _args: &[Value]) -> (bool, Value) {
        // 对齐 app/api.py::get_app_info。零 Python：python 字段标注 rust 后端版本。
        let db = self.db_path().to_string_lossy().to_string();
        // 一次连接读回全部设置：旧实现每个 key 都开一次 SQLite，首屏 5 个 key 就要几十毫秒。
        let settings = magic_db::all_settings(&db, &std::collections::HashMap::new()).unwrap_or_default();
        let gs = |k: &str| -> String {
            settings.get(k)
                .map(|v| match v { Value::String(s) => s.clone(), _ => v.to_string() })
                .unwrap_or_default()
        };
        let theme = {
            let t = gs("theme").trim().to_lowercase();
            if t == "light" || t == "dark" { t } else { "light".to_string() }
        };
        let poster_columns = {
            let n = gs("poster_columns").trim().parse::<i64>().unwrap_or(0);
            if n == 0 || (2..=10).contains(&n) { n } else { 0 }
        };
        let potplayer = {
            let p = gs("potplayer_path");
            if p.is_empty() { r"D:\tool\DAUM\PotPlayer\PotPlayerMini64.exe".to_string() } else { p }
        };
        (true, json!({
            "version": self.version,
            "app_dir": self.resource_dir.to_string_lossy(),
            "db_path": db,
            "potplayer": potplayer,
            "python": format!("rust-{}", env!("CARGO_PKG_VERSION")),
            "theme": theme,
            "poster_columns": poster_columns,
            "backend": "rust",
            "ok": true,
        }))
    }

    fn get_settings(&self, _args: &[Value]) -> (bool, Value) {
        // P0：补齐 autostart 字段；完整 settings 待 magic-db 接入（任务 57）。
        let exe = std::env::current_exe().unwrap_or_default();
        let exe_str = exe.to_string_lossy();
        let cmd = magic_native::runtime::autostart_command(true, &exe_str, "", "");
        let status = magic_native::win32::registry::status_result(&cmd);
        (true, json!({
            "ok": true,
            "settings": {
                "autostart_enabled": status.get("enabled").cloned().unwrap_or(Value::Bool(false)),
                "autostart_command": status.get("command").cloned().unwrap_or(Value::Null),
            },
            "_pending": "full settings require magic-db (task 57)",
        }))
    }

    fn set_theme(&self, args: &[Value]) -> (bool, Value) {
        let raw = args.first().and_then(|v| v.as_str()).unwrap_or("").trim().to_lowercase();
        if raw != "light" && raw != "dark" {
            return (false, json!({"ok": false, "error": "主题只支持 light / dark"}));
        }
        let dark = raw == "dark";
        if let Some(sink) = &self.theme_sink {
            sink(dark);
        }
        (true, json!({"ok": true, "theme": raw}))
    }

    fn sync_native_theme(&self, _args: &[Value]) -> (bool, Value) {
        let dark = super::DARK_THEME.load(std::sync::atomic::Ordering::Relaxed);
        if let Some(sink) = &self.theme_sink {
            sink(dark);
        }
        (true, json!({"ok": true, "theme": if dark { "dark" } else { "light" }}))
    }

    fn autostart_status(&self, _args: &[Value]) -> (bool, Value) {
        let exe = std::env::current_exe().unwrap_or_default();
        let exe_str = exe.to_string_lossy();
        let cmd = magic_native::runtime::autostart_command(true, &exe_str, "", "");
        let status = magic_native::win32::registry::status_result(&cmd);
        (true, status)
    }

    // ---- 播放器控制（任务 55）----

    fn db_path(&self) -> PathBuf { self.data_dir.join("library.db") }

    fn potplayer_exe(&self) -> String {
        let path = self.db_path().to_string_lossy().to_string();
        let defaults = std::collections::HashMap::new();
        magic_db::get_setting(&path, "potplayer_path", None, &defaults)
            .ok().flatten()
            .unwrap_or_else(|| r"D:\tool\DAUM\PotPlayer\PotPlayerMini64.exe".to_string())
    }

    fn player_bindings(&self, _args: &[Value]) -> (bool, Value) {
        let bindings: serde_json::Map<String, Value> = magic_native::potplayer::DEFAULT_KEY_BINDINGS
            .iter().map(|(k, _)| {
                let key = self.pot_key(k);
                (k.to_string(), Value::String(key))
            }).collect();
        (true, json!({"ok": true, "bindings": bindings}))
    }

    /// 读取一个播放动作的键位：设置项 `pot_key_<action>` 覆盖默认值。
    /// Python 版 `potplayer.binding()` 从 DB 读同名设置，缺了它用户自定义键位全部失效。
    fn pot_key(&self, action: &str) -> String {
        let path = self.db_path().to_string_lossy().to_string();
        let key = format!("pot_key_{}", action);
        let override_val = magic_db::get_setting(&path, &key, None, &std::collections::HashMap::new())
            .ok().flatten();
        magic_native::potplayer::binding(action, override_val.as_deref())
    }

    /// 解析 PotPlayer 窗口句柄：内嵌播放后 PotPlayer 变成 WS_CHILD，
    /// `FindWindowW` 找不到顶层窗口，必须回退到 embed 状态里缓存的 hwnd。
    /// 对齐 Python `potplayer.find_window()` 的 `_cached_embedded_hwnd()` 回退分支。
    fn pot_hwnd(&self) -> isize {
        let cached = magic_native::win32::embed::status_locked()
            .get("pot_hwnd").and_then(|v| v.as_i64()).unwrap_or(0) as isize;
        magic_native::win32::potplayer_win::find_window(cached)
    }

    fn player_speed(&self, args: &[Value]) -> (bool, Value) {
        use magic_native::potplayer as pot;
        use magic_native::win32::potplayer_win as win;
        let target = args.first().and_then(|v| v.as_f64()).unwrap_or(1.0);
        let path = self.db_path().to_string_lossy().to_string();
        // 设置页写入的是 pot_speed_step（见 write_api.rs 白名单）；此前误读 speed_step，
        // 导致用户调步进后算法仍用默认 0.25。
        let step_raw = magic_db::get_setting(&path, "pot_speed_step", None, &std::collections::HashMap::new())
            .ok().flatten();
        let step = pot::speed_step(step_raw.as_deref());
        let plan = pot::speed_plan(target, step);
        let ok = plan.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        if !ok { return (false, plan); }
        // 关键修复：旧 Rust 版只算 plan 就返回 ok=true，从不投按键——界面提示
        // 「倍速已设为 1.5×」但 PotPlayer 毫无变化。对齐 Python apply_speed：
        // 先复位到 1.0，再按 N 次加速键，结果与当前倍速无关、可重复调用。
        let hwnd = self.pot_hwnd();
        if hwnd == 0 {
            return (false, json!({"ok": false, "error": "PotPlayer 未运行"}));
        }
        let reset_key = self.pot_key("reset_speed");
        let reset_vk = pot::VK_CODES.iter().find(|(k, _)| *k == reset_key).map(|(_, vk)| *vk).unwrap_or(0);
        if reset_vk == 0 || !win::post_key(hwnd, reset_vk as u32) {
            return (false, json!({"ok": false, "error": "倍速复位失败（播放器窗口可能已关闭）"}));
        }
        let presses = plan.get("presses").and_then(|v| v.as_u64()).unwrap_or(0);
        let faster_key = self.pot_key("faster");
        let faster_vk = pot::VK_CODES.iter().find(|(k, _)| *k == faster_key).map(|(_, vk)| *vk).unwrap_or(0);
        if presses > 0 && faster_vk == 0 {
            return (false, json!({"ok": false, "error": "加速键位无效"}));
        }
        for _ in 0..presses {
            if !win::post_key(hwnd, faster_vk as u32) {
                return (false, json!({"ok": false, "error": "倍速调整失败（播放器窗口可能已关闭）"}));
            }
        }
        (true, plan)
    }

    /// control 三通道：WM_COMMAND → POT_SET_PLAY_STATUS → 模拟按键，每条发后复查状态。
    fn player_control(&self, args: &[Value]) -> (bool, Value) {
        use magic_native::potplayer as pot;
        use magic_native::win32::potplayer_win as win;
        let action = args.first().and_then(|v| v.as_str()).unwrap_or("");
        // 内嵌后 PotPlayer 是子窗口，find_window(0) 找不到；必须带 embed 缓存 hwnd 回退。
        let hwnd = self.pot_hwnd();
        if hwnd == 0 {
            return (false, json!({"ok": false, "error": "指令没有送出去（播放器窗口可能已关闭）"}));
        }
        let before = win::send(hwnd, pot::POT_GET_PLAY_STATUS as u32, 0);
        let want = pot::action_target(action);
        if let Some(target) = want {
            if before == target {
                return (true, json!({"ok": true, "action": action, "state": before, "via": "already"}));
            }
        }
        // 通道 1：WM_COMMAND
        let cmd = pot::pot_cmd(action);
        let mut via = "";
        if cmd != 0 && win::post_command(hwnd, cmd as u32) {
            via = "command";
        }
        // 通道 2：POT_SET_PLAY_STATUS
        if via.is_empty() {
            if let Some(code) = pot::status_code(action) {
                if win::post_status(hwnd, pot::POT_SET_PLAY_STATUS as u32, code as isize) {
                    via = "status";
                }
            }
        }
        // 通道 3：模拟按键。对齐 Python：fullscreen 没有 WM_COMMAND/状态码，
        // 只能走这条通道（键位默认 ENTER）；play_pause/stop 作为前两条通道失败后的兜底。
        // 键位一律读用户自定义设置，不能再用 binding(action, None) 写死默认值。
        if via.is_empty() && matches!(action, "play_pause" | "stop" | "fullscreen") {
            let key = self.pot_key(action);
            if let Some((_, vk)) = pot::VK_CODES.iter().find(|(k, _)| *k == key) {
                if win::post_key(hwnd, *vk as u32) { via = "key"; }
            }
        }
        if via.is_empty() {
            return (false, json!({"ok": false, "error": "指令没有送出去（播放器窗口可能已关闭）"}));
        }
        // 复查状态（最多 5 次 × 40ms）
        let mut state = before;
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(40));
            state = win::send(hwnd, pot::POT_GET_PLAY_STATUS as u32, 0);
            if let Some(t) = want { if state == t { break; } }
        }
        let ok = match want { Some(t) => state == t, None => true };
        (ok, json!({"ok": ok, "action": action, "state": state, "via": via}))
    }

    /// 解析播放目标：(路径, 断点毫秒, 展示标题)。对齐 app/api.py::_play_target。
    /// 用户从「继续观看」移除过的条目，这里重新播放时让它回来（只清 dismissed_at，进度保留）。
    fn play_target(&self, file_id: i64, from_start: bool) -> Result<(String, i64, String), Value> {
        let db = self.db_path().to_string_lossy().to_string();
        let rec = magic_db::row(&db, "SELECT * FROM media_files WHERE id = ?", &[json!(file_id)])
            .ok().flatten().ok_or_else(|| json!({"ok": false, "error": "找不到该文件记录"}))?;
        let path = rec.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !std::path::Path::new(&path).exists() {
            let deleted = rec.get("deleted_at").and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty()).unwrap_or(false);
            let missing = rec.get("missing_since").and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty()).unwrap_or(false);
            if deleted {
                return Err(json!({"ok": false, "error": "本地文件已移入回收站；观看记录已保留，恢复文件后再播放"}));
            }
            if missing {
                return Err(json!({"ok": false, "error": "文件所在目录当前不可达（移动硬盘没插 / 网络盘掉线 / 盘符变了）。观看进度已完整保留——插回硬盘后在设置页用「路径重定位」修正路径即可继续播放"}));
            }
            return Err(json!({"ok": false, "error": "文件不在扫描库中或已被移动，请先扫描所在目录"}));
        }
        let as_i64 = |v: Option<&Value>| -> i64 {
            match v {
                Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
                Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
                _ => 0,
            }
        };
        let mut position = 0i64;
        if !from_start {
            if let Some(pr) = magic_db::row(&db,
                "SELECT position_ms, completed FROM watch_progress WHERE file_id = ?", &[json!(file_id)])
                .ok().flatten()
            {
                if as_i64(pr.get("completed")) == 0 {
                    position = as_i64(pr.get("position_ms"));
                }
            }
        }
        let _ = magic_db::execute(&db,
            "UPDATE watch_progress SET dismissed_at = NULL WHERE file_id = ? AND dismissed_at IS NOT NULL",
            &[json!(file_id)]);
        let title = ["title_cn", "title_guess", "filename"].iter()
            .find_map(|k| rec.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()).map(|s| s.to_string()))
            .unwrap_or_default();
        Ok((path, position, title))
    }

    /// 软件内播放的公共实现：起播 → 等窗口 → attach → 失败降级。
    /// 对齐 app/embedded_player.py::play：任一环节失败都让 PotPlayer 独立窗口照常播放，
    /// embedded=false 不是错误，前端会据此提示「已自动降级」。
    fn embed_play(&self, path: &str, position_ms: i64, rect: &Value, title: String) -> (bool, Value) {
        use magic_native::potplayer as pot;
        use magic_native::win32::embed;
        let exe = self.potplayer_exe();
        if !std::path::Path::new(&exe).exists() {
            return (false, json!({"ok": false, "error": format!("找不到 PotPlayer：{}", exe)}));
        }
        let argv = pot::play_args(&exe, path, position_ms, true);
        let mut cmd = std::process::Command::new(&argv[0]);
        cmd.args(&argv[1..]);
        if let Err(e) = cmd.spawn() {
            return (false, json!({"ok": false, "error": e.to_string(), "embedded": false}));
        }
        let bluetooth = self.bluetooth_probe();
        // 等窗口：PotPlayer 异步启动，短轮询最多 4 秒（对齐 Python wait_window=4.0）。
        // 换集时当前 PotPlayer 已被 /current 复用成内嵌子窗口，FindWindowW 找不到它；
        // 必须走 pot_hwnd()（先查 embed 缓存），否则每次换集都超时降级、画面看似没切换。
        let pot_hwnd = {
            let start = std::time::Instant::now();
            let mut h = 0isize;
            while start.elapsed() < Duration::from_secs(4) {
                h = self.pot_hwnd();
                if h != 0 { break; }
                std::thread::sleep(Duration::from_millis(50));
            }
            h
        };
        if pot_hwnd == 0 {
            return (true, json!({"ok": true, "embedded": false, "fallback": true,
                "reason": "未检测到 PotPlayer 窗口，已自动切回独立窗口播放",
                "position_ms": position_ms, "args": argv, "bluetooth": bluetooth}));
        }
        let main_hwnd = embed::find_main_window(true);
        if main_hwnd == 0 {
            let _ = embed::detach_locked();
            return (true, json!({"ok": true, "embedded": false, "fallback": true,
                "reason": "找不到主窗口句柄，已自动切回独立窗口播放",
                "position_ms": position_ms, "args": argv, "bluetooth": bluetooth}));
        }
        let px_rect = embed::rect_from_css(rect, None);
        let attached = embed::attach_locked(pot_hwnd, main_hwnd, px_rect);
        if attached.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            let mut out = attached;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("ok".to_string(), json!(true));
                obj.insert("embedded".to_string(), json!(true));
                obj.insert("fallback".to_string(), json!(false));
                obj.insert("title".to_string(), json!(title));
                obj.insert("position_ms".to_string(), json!(position_ms));
                obj.insert("args".to_string(), json!(argv));
                obj.insert("bluetooth".to_string(), bluetooth);
            }
            (true, out)
        } else {
            let reason = attached.get("error").and_then(|v| v.as_str()).unwrap_or("内嵌失败");
            let _ = embed::detach_locked();
            (true, json!({"ok": true, "embedded": false, "fallback": true,
                "reason": format!("内嵌失败（{}），已自动切回独立窗口播放", reason),
                "position_ms": position_ms, "args": argv, "bluetooth": bluetooth}))
        }
    }

    fn play_embedded(&self, args: &[Value]) -> (bool, Value) {
        let file_id = args.first().and_then(|v| v.as_i64()).unwrap_or(0);
        let from_start = args.get(1).and_then(|v| v.as_bool()).unwrap_or(false);
        let rect = args.get(2).cloned().unwrap_or_else(|| json!({}));
        let (path, position, title) = match self.play_target(file_id, from_start) {
            Ok(v) => v,
            Err(e) => return (false, e),
        };
        self.embed_play(&path, position, &rect, title)
    }

    fn play_embedded_path(&self, args: &[Value]) -> (bool, Value) {
        let path = args.first().and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let p = std::path::Path::new(&path);
        if !p.is_file() {
            return (false, json!({"ok": false, "error": "文件不存在或已被移动"}));
        }
        let suffix = p.extension().and_then(|e| e.to_str())
            .map(|s| format!(".{}", s.to_lowercase())).unwrap_or_default();
        if !magic_native::fileops::VIDEO_EXTS.contains(&suffix.as_str()) {
            return (false, json!({"ok": false, "error": "不是受支持的视频文件"}));
        }
        let rect = args.get(1).cloned().unwrap_or_else(|| json!({}));
        let title = p.file_name().and_then(|n| n.to_str()).unwrap_or(&path).to_string();
        self.embed_play(&path, 0, &rect, title)
    }

    /// 起播：拼参数 → Popen → 挂蓝牙结果。这里用 std::process::Command 替代 subprocess.Popen。
    ///
    /// 首参有两种形态，必须按类型区分（Python 侧本是两个方法）：
    /// - 数字 file_id：`playSmart('id', ...)` 与上一集/下一集换集走这条，须经
    ///   `play_target` 解析成真实路径 + 断点位置。旧实现只读 `as_str()`，数字
    ///   进来变空路径 → 「视频文件不存在」→ 换集按钮看着没效果。
    /// - 字符串路径：`play_external`（全盘快搜等）直接用路径，固定从头播。
    fn play_file(&self, args: &[Value]) -> (bool, Value) {
        use magic_native::potplayer as pot;
        // 分派必须先判首参类型：数字是 file_id（换集链），字符串是路径（play_external）。
        let (path, position_ms) = match play_arg_kind(args) {
            PlayArg::Id(file_id, from_start) => match self.play_target(file_id, from_start) {
                Ok((p, pos, _title)) => (p, pos),
                Err(e) => return (false, e),
            },
            PlayArg::Path(s, pos) => (s, pos),
            PlayArg::Invalid => (String::new(), 0),
        };
        let exe = self.potplayer_exe();
        if !std::path::Path::new(&exe).exists() {
            return (false, json!({"ok": false, "error": format!("找不到 PotPlayer：{}", exe)}));
        }
        if !std::path::Path::new(&path).exists() {
            return (false, json!({"ok": false, "error": format!("视频文件不存在：{}", path)}));
        }
        let argv = pot::play_args(&exe, &path, position_ms, true);
        let mut cmd = std::process::Command::new(&argv[0]);
        cmd.args(&argv[1..]);
        match cmd.spawn() {
            Ok(_) => {
                // 蓝牙挂接：默认名空=禁用，静默不影响起播（符合项目铁律）。
                let bt = self.bluetooth_probe();
                (true, json!({"ok": true, "args": argv, "bluetooth": bt}))
            }
            Err(e) => (false, json!({"ok": false, "error": e.to_string()})),
        }
    }

    fn bluetooth_probe(&self) -> Value {
        // COM 枚举待任务 56 落地；当前按「默认名空=禁用」静默降级。
        let path = self.db_path().to_string_lossy().to_string();
        let name = magic_db::get_setting(&path, "bluetooth_speaker_name", None, &std::collections::HashMap::new())
            .ok().flatten().unwrap_or_default();
        let name = name.trim().to_string();
        if name.is_empty() {
            json!({"status": "disabled", "device": "", "message": "", "action": ""})
        } else {
            json!({"status": "error", "device": "", "message": "蓝牙设备检测不可用：COM 枚举待迁移", "action": ""})
        }
    }

    fn embed_status(&self, _args: &[Value]) -> (bool, Value) {
        let mut v = magic_native::win32::embed::status_locked();
        if let Some(obj) = v.as_object_mut() {
            let path = self.db_path().to_string_lossy().to_string();
            let enabled = magic_db::get_int(&path, "embed_player", 1, &std::collections::HashMap::new()).unwrap_or(1);
            obj.insert("enabled".to_string(), json!(enabled));
        }
        (true, json!({"ok": true, "status": v}))
    }

    fn embed_sync(&self, args: &[Value]) -> (bool, Value) {
        let rect = args.first().cloned().unwrap_or(json!({}));
        let physical = magic_native::win32::embed::rect_from_css(&rect, None);
        let v = magic_native::win32::embed::sync_locked(physical);
        let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
        (ok, v)
    }

    fn embed_stop(&self, _args: &[Value]) -> (bool, Value) {
        let v = magic_native::win32::embed::detach_locked();
        (true, v)
    }

    fn open_bluetooth_settings(&self, _args: &[Value]) -> (bool, Value) {
        #[cfg(windows)]
        {
            match std::process::Command::new("cmd").args(["/c", "start", "ms-settings:bluetooth"]).spawn() {
                Ok(_) => (true, json!({"ok": true})),
                Err(e) => (false, json!({"ok": false, "error": e.to_string()})),
            }
        }
        #[cfg(not(windows))]
        { (false, json!({"ok": false, "error": "仅 Windows 支持"})) }
    }

    // ---- 封面本地闭环（任务 56）----

    fn cover_dir(&self) -> PathBuf { self.data_dir.join("covers") }
    fn assets_cover_dir(&self) -> PathBuf { self.resource_dir.join("assets").join("covers") }
    fn thumbs_dir(&self) -> PathBuf { self.data_dir.join("thumbs") }

    fn cover_data_uris(&self, args: &[Value]) -> (bool, Value) {
        let titles: Vec<String> = args.first()
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        let db = self.db_path().to_string_lossy().to_string();
        // 第五个参数是 data_dir，缩略图函数内部会自己 join("thumbs")。
        // 曾误传 thumbs_dir()，导致缩略图落到 <data>/thumbs/thumbs/，
        // 磁盘缓存永远读不到，回退到重解原图（表现为整墙转圈/破图）。
        let uris = super::cover_api::data_uris(
            &titles, &db, &self.cover_dir(), &self.assets_cover_dir(), &self.data_dir, &self.thumb_http_base,
        );
        // 对齐 app/api.py::cover_data_uris：直接返回 {title: URL} 字典。
        // 前端 coverUris() 用 Object.entries(got) 解包，多包一层 {ok,uris} 会让
        // 每张卡片都查不到封面 → 全部显示占位图（迁移时的静默回归）。
        (true, uris)
    }

    fn cover_is_manual(&self, args: &[Value]) -> (bool, Value) {
        let title = args.first().and_then(|v| v.as_str()).unwrap_or("");
        let name = magic_media::covers::manual_filename(title);
        let is_manual = self.cover_dir().join(&name).is_file();
        (true, json!({"ok": true, "manual": is_manual}))
    }

    fn cover_status(&self, _args: &[Value]) -> (bool, Value) {
        let cached = std::fs::read_dir(self.cover_dir()).ok()
            .map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().is_file()).count())
            .unwrap_or(0);
        (true, json!({"ok": true, "running": false, "cached": cached, "done": 0, "failed": 0}))
    }

    fn set_cover(&self, args: &[Value]) -> (bool, Value) {
        let title = args.first().and_then(|v| v.as_str()).unwrap_or("").trim();
        let image_arg = args.get(1).and_then(|v| v.as_str()).unwrap_or("");
        let key_title = magic_media::covers::season_key(title);
        if key_title.is_empty() {
            return (false, json!({"ok": false, "error": "作品名为空"}));
        }
        let bytes = match super::cover_api::read_image_arg(image_arg) {
            Ok(b) => b,
            Err(e) => return (false, json!({"ok": false, "error": e})),
        };
        let (ok, why) = super::cover_api::validate_image_bytes(&bytes);
        if !ok { return (false, json!({"ok": false, "error": why})); }
        let dest = self.cover_dir().join(magic_media::covers::cache_filename(&key_title));
        if let Err(e) = std::fs::create_dir_all(self.cover_dir()).and_then(|_| std::fs::write(&dest, &bytes)) {
            return (false, json!({"ok": false, "error": format!("写入封面失败：{e}")}));
        }
        // subjects 记录 source=manual（对齐 save_cover_record，并解除墓碑）
        let db = self.db_path().to_string_lossy().to_string();
        let now = magic_db::now();
        let name = dest.file_name().and_then(|s| s.to_str()).unwrap_or("");
        // subjects.title_cn 只有普通 INDEX（非 UNIQUE），不能用 ON CONFLICT；先 UPDATE 再 INSERT。
        let updated = magic_db::execute(&db,
            "UPDATE subjects SET cover_local=?, source='manual', updated_at=? \
             WHERE title_cn=? AND source='manual'",
            &[json!(name), json!(now), json!(title)]).unwrap_or(0);
        if updated == 0 {
            let _ = magic_db::execute(&db,
                "INSERT INTO subjects(title_cn, cover_local, source, created_at) VALUES (?,?,'manual',?)",
                &[json!(title), json!(name), json!(now)]);
        }
        super::cover_api::mark_cleared(&db, &magic_media::covers::manual_marker(title), false);
        (true, json!({"ok": true, "file": name, "title": key_title, "size": bytes.len(), "source": "manual"}))
    }

    fn clear_cover(&self, args: &[Value]) -> (bool, Value) {
        let title = args.first().and_then(|v| v.as_str()).unwrap_or("");
        let marker = magic_media::covers::manual_marker(title);
        if marker.is_empty() {
            return (false, json!({"ok": false, "error": "作品名为空"}));
        }
        let name = magic_media::covers::manual_filename(title);
        let db = self.db_path().to_string_lossy().to_string();
        // 铁律：DB 零 DELETE（subjects 无 deleted_at 列），用清空 source/cover_local 标记失效。
        let _ = magic_db::execute(&db,
            "UPDATE subjects SET source='', cover_local='', updated_at=? WHERE source='manual' AND cover_local=?",
            &[json!(magic_db::now()), json!(name)]);
        let dest = self.cover_dir().join(&name);
        if dest.is_file() { let _ = std::fs::remove_file(&dest); }
        super::cover_api::mark_cleared(&db, &marker, true);
        (true, json!({"ok": true}))
    }

    // ---- 守护进程管理（心跳标记，替代 psutil 进程枚举）----

    fn daemon_heartbeat(&self) -> i64 {
        let path = self.db_path().to_string_lossy().to_string();
        magic_db::get_int(&path, "daemon_heartbeat", 0, &std::collections::HashMap::new()).unwrap_or(0)
    }

    fn now_secs() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_secs() as i64
    }

    /// 「后台进程」页一次取回守护 / 封面 / 快照 / 远程状态，纯只读。
    /// 对齐 Python api.py::process_status；缺数据的地方给确定性的空值，
    /// 绝不让前端停在「检测中…」。
    fn process_status(&self) -> (bool, Value) {
        let db = self.db_path().to_string_lossy().to_string();
        // 后台页一次要读十几个 settings：批量读避免十几次 SQLite connect。
        let settings = magic_db::all_settings(&db, &std::collections::HashMap::new()).unwrap_or_default();
        let gs = |k: &str| -> String {
            settings.get(k)
                .map(|v| match v { Value::String(s) => s.clone(), _ => v.to_string() })
                .unwrap_or_default()
        };
        let hb = gs("daemon_heartbeat").parse::<i64>().unwrap_or(0);
        let daemon_running = hb > 0 && Self::now_secs() - hb <= 6;
        let auto_start = {
            let v = gs("daemon_auto_start");
            !v.is_empty() && v != "0" && v.to_lowercase() != "false"
        };
        let cover = self.cover_status(&[]).1;
        let cached = cover.get("cached").and_then(|v| v.as_i64()).unwrap_or(0);
        let covers = json!({
            "ok": true, "running": false, "total": 0, "done": 0, "failed": 0,
            "current": "", "last_query": "", "last_hit": "", "recent_failures": [],
            "source_hits": {}, "started_at": "", "finished_at": "", "error": "",
            "cancel": false, "cached": cached,
        });
        // 快照包目录：与 Python snapshot.DOCS 一致，找不到就返回空状态。
        let docs = self.resource_dir.join("docs");
        let mut latest = Value::Null;
        let mut total = 0i64;
        if let Ok(rd) = std::fs::read_dir(&docs) {
            let mut pkgs: Vec<_> = rd.filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().starts_with("封面积累_")
                    && e.file_name().to_string_lossy().ends_with(".tar.gz"))
                .filter_map(|e| e.metadata().ok().map(|m| (m.modified().ok(), e)))
                .collect();
            pkgs.sort_by(|a, b| b.0.cmp(&a.0));
            total = pkgs.len() as i64;
            if let Some((Some(mt), e)) = pkgs.first() {
                let name = e.file_name().to_string_lossy().to_string();
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                let saved_at = chrono::DateTime::<chrono::Local>::from(mt.clone())
                    .format("%Y-%m-%d %H:%M:%S").to_string();
                latest = json!({"name": name, "size": size, "saved_at": saved_at});
            }
        }
        let vault = gs("obsidian_vault");
        let notes_rel = gs("obsidian_notes");
        let notes = if vault.is_empty() { String::new() } else {
            PathBuf::from(&vault).join(if notes_rel.is_empty() { "Magic Video" } else { &notes_rel })
                .to_string_lossy().to_string()
        };
        let (generated_at, counts) = {
            let manifest = PathBuf::from(&notes).join("manifest.json");
            match std::fs::read_to_string(manifest).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                Some(m) => (
                    m.get("generated_at").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    m.get("counts").cloned().unwrap_or(json!({})),
                ),
                None => (String::new(), json!({})),
            }
        };
        let port = gs("remote_port").parse::<i64>().unwrap_or(8766);
        let remote = json!({
            "ok": true, "running": false, "listening": false, "pid": Value::Null,
            "port": port, "bind": gs("remote_bind"), "token_set": !gs("remote_token").is_empty(),
        });
        (true, json!({
            "ok": true,
            "daemon": {"running": daemon_running, "pid": Value::Null, "auto_start": auto_start},
            "covers": covers,
            "cover_dir": self.cover_dir().to_string_lossy().to_string(),
            "snapshot": {"ok": true, "total": total, "latest": latest,
                "generated_at": generated_at, "counts": counts,
                "notes": notes, "vault": vault},
            "remote": remote,
        }))
    }

    fn daemon_running(&self, _args: &[Value]) -> (bool, Value) {
        let hb = self.daemon_heartbeat();
        let running = hb > 0 && Self::now_secs() - hb <= 6;
        if running { (true, json!({"running": true, "heartbeat": hb})) }
        else { (true, json!({"running": false})) }
    }

    fn start_daemon(&self, _args: &[Value]) -> (bool, Value) {
        if self.daemon_heartbeat() > 0 && Self::now_secs() - self.daemon_heartbeat() <= 6 {
            return (true, json!({"ok": true, "already": true}));
        }
        let exe = std::env::current_exe();
        let exe = match exe { Ok(e) => e, Err(e) => return (false, json!({"ok": false, "error": e.to_string()})) };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--daemon");
        #[cfg(windows)]
        {
            // 即使 exe 退回控制台子系统也不弹黑框；双保险。
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.spawn() {
            Ok(child) => (true, json!({"ok": true, "pid": child.id()})),
            Err(e) => (false, json!({"ok": false, "error": e.to_string()})),
        }
    }

    fn stop_daemon(&self, _args: &[Value]) -> (bool, Value) {
        let path = self.db_path().to_string_lossy().to_string();
        let running = self.daemon_heartbeat() > 0 && Self::now_secs() - self.daemon_heartbeat() <= 6;
        let _ = magic_db::set_setting(&path, "daemon_stop_request", "1");
        (true, json!({"ok": true, "stopped": if running { 1 } else { 0 }}))
    }

    fn ensure_daemon_auto_start(&self, _args: &[Value]) -> (bool, Value) {
        let path = self.db_path().to_string_lossy().to_string();
        let enabled = magic_db::get_int(&path, "daemon_auto_start", 1, &std::collections::HashMap::new()).unwrap_or(1);
        if enabled != 1 {
            return (true, json!({"ok": true, "started": false, "disabled": true}));
        }
        if self.daemon_heartbeat() > 0 && Self::now_secs() - self.daemon_heartbeat() <= 6 {
            return (true, json!({"ok": true, "started": false, "already": true}));
        }
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => return (true, json!({"ok": false, "started": false, "error": e.to_string()})),
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--daemon");
        #[cfg(windows)]
        {
            // 即使 exe 退回控制台子系统也不弹黑框；双保险。
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.spawn() {
            Ok(_) => (true, json!({"ok": true, "started": true})),
            Err(e) => (true, json!({"ok": false, "started": false, "error": e.to_string()})),
        }
    }

    #[allow(dead_code)]
    pub fn resource_dir(&self) -> &PathBuf { &self.resource_dir }
    #[allow(dead_code)]
    pub fn data_dir(&self) -> &PathBuf { &self.data_dir }
}

/// play_file 首参的形态。数字=库内 file_id（换集链），字符串=外部路径（全盘快搜）。
/// 抽成纯函数是为了让它可被单测逐值断言——否则「数字被 as_str 读成空路径」
/// 这类 bug 会一路绿灯（参见 docs/IMPLEMENTATION_NOTES.md 第 22 节教训）。
#[derive(Debug, PartialEq)]
enum PlayArg {
    Id(i64, bool),       // (file_id, from_start)
    Path(String, i64),   // (path, position_ms)
    Invalid,
}

fn play_arg_kind(args: &[Value]) -> PlayArg {
    match args.first() {
        Some(Value::Number(n)) => {
            let id = n.as_i64().unwrap_or(0);
            let from_start = args.get(1).and_then(|v| v.as_bool()).unwrap_or(false);
            PlayArg::Id(id, from_start)
        }
        Some(Value::String(s)) => {
            let pos = args.get(1).and_then(|v| v.as_i64()).unwrap_or(0);
            PlayArg::Path(s.clone(), pos)
        }
        _ => PlayArg::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_arg_kind_distinguishes_id_from_path() {
        // 上一集/下一集换集链：playSmart('id', file_id, fromStart) → call('play_file', 数字, bool)
        // 必须判成 Id，绝不能被 as_str() 读成空路径（那会报「视频文件不存在」、换集无效）。
        assert_eq!(
            play_arg_kind(&[json!(338), json!(true)]),
            PlayArg::Id(338, true)
        );
        assert_eq!(
            play_arg_kind(&[json!(339), json!(false)]),
            PlayArg::Id(339, false)
        );
        // 字符串形态：全盘快搜 play_external(path)，仍是路径语义。
        assert_eq!(
            play_arg_kind(&[Value::String("E:\\x\\a.mkv".into())]),
            PlayArg::Path("E:\\x\\a.mkv".into(), 0)
        );
        assert_eq!(play_arg_kind(&[]), PlayArg::Invalid);
    }

    #[test]
    fn dispatch_known_and_unknown() {
        // Api::new 现在会 init_db，绝不能把测试库写到 D:/data 这类真实路径。
        let tmp = std::env::temp_dir().join(format!("magic-app-api-test-{}", std::process::id()));
        let api = Api::new(PathBuf::from("D:/app"), tmp);
        let (ok, v) = api.dispatch("get_app_info", &[]);
        assert!(ok);
        assert_eq!(v["backend"], "rust");
        let (ok, v) = api.dispatch("no_such_method", &[]);
        assert!(!ok);
        assert!(v.as_str().unwrap().contains("未实现"));
    }

    #[test]
    fn set_theme_validation() {
        let api = Api::new(PathBuf::from("D:/app"), PathBuf::from("D:/data"));
        let (ok, _) = api.dispatch("set_theme", &[Value::String("blue".into())]);
        assert!(!ok);
        let (ok, v) = api.dispatch("set_theme", &[Value::String(" DARK ".into())]);
        assert!(ok);
        assert_eq!(v["theme"], "dark");
    }
}
