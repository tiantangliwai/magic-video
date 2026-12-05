//! Magic Video —— 零 Python 运行时的 Rust 主程序。
//! 原生窗口 tao + WebView2(wry)，复用 web/ 现有 HTML UI，JS bridge 走 IPC。

// release/打包版走 GUI 子系统，不再弹控制台；dev 构建保留控制台便于 --dump-bridge 等诊断。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod bridge;
mod config;
mod cover_api;
mod everything_api;
mod import_api;
mod io_api;
mod local_http;
mod misc_api;
mod poster_api;
mod sync_api;
mod service_api;
mod system_api;
mod wall_cache;
mod write_api;

#[cfg(test)]
mod perf_probe;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use api::Api;
use config::Layout;
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::WindowExtWindows,
    window::WindowBuilder,
};
use wry::{
    http::{Request, Response},
    WebViewBuilder,
};

fn app_window_icon() -> Option<tao::window::Icon> {
    // 随源码编译进二进制，打包版不依赖外部文件也能显示窗口 / 任务栏图标。
    let bytes = include_bytes!("../../../../assets/brand/app-icon.png");
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = image.dimensions();
    tao::window::Icon::from_rgba(image.into_raw(), w, h).ok()
}

/// IPC handler → 主循环的事件：需要在持有 webview 的线程里 eval JS。
enum UserEvent {
    EvalScript(String),
    ApplyTheme(bool),
}

/// 软件主题态（对应 theme_native._DARK）：建窗前置位，供 API/标题栏读取。
static DARK_THEME: AtomicBool = AtomicBool::new(false);
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// release 是 GUI 子系统，stderr 无处可见；启动/渲染失败必须落盘，否则只能看到白屏。
fn startup_log(msg: &str) {
    let Some(dir) = LOG_DIR.get() else { return };
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("app.log"))
    {
        use std::io::Write;
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

fn install_startup_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        startup_log(&format!("PANIC: {info}"));
    }));
}

fn main() -> wry::Result<()> {
    // 子命令分支（对应 run.py:56-70）：自检先行；守护/远程服务稍后迁（任务 55/56）。
    let args: Vec<String> = std::env::args().skip(1).collect();
    // bun dev 传入：启用 WebView2 DevTools，右键检查 / 建窗后自动打开。
    let debug = args.iter().any(|a| a == "--debug");
    // 命令行数据/资源目录覆盖：explorer ShellExecute 启动（脱离工具链 DLL 注入）时
    // 无法传环境变量，dev 用这两个参数指定隔离库与源码资源根，优先级同环境变量。
    let arg_after = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args.iter().any(|a| a == "--selftest") {
        return run_selftest();
    }
    if args.iter().any(|a| a == "--daemon") {
        return run_daemon_entry();
    }
    if args.iter().any(|a| a == "--remote-server") {
        return run_remote_entry();
    }
    if args.iter().any(|a| a == "--api-parity") {
        return run_api_parity();
    }
    if args.iter().any(|a| a == "--dump-bridge") {
        print!("{}", bridge::init_script());
        return Ok(());
    }

    // 单实例：重复启动只激活已有窗口后退出，绝不初始化第二个 WebView2。
    if !magic_native::win32::instance::guard() {
        eprintln!("[magic-video] 已有实例运行，激活后退出");
        return Ok(());
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let data_override = arg_after("--data-dir")
        .unwrap_or_else(|| std::env::var("MAGIC_VIDEO_DATA_DIR").unwrap_or_default());
    let portable = exe_dir.join("portable.txt").exists();
    // 资源根覆盖：源码版验证时 exe 在 target/debug 下，需要指向项目根；打包版不设则用 exe 目录。
    let res_override = arg_after("--res-dir")
        .unwrap_or_else(|| std::env::var("MAGIC_VIDEO_RES_DIR").unwrap_or_default());
    let resource_dir = if !res_override.is_empty() {
        PathBuf::from(res_override)
    } else {
        // 打包版：exe 旁边就是 web/；源码版手动双击 target/{debug,release}/magic-video.exe
        // 时 exe 旁边没有 web/，需向上找含 web/index.html 的项目根，否则页面 404。
        find_resource_root(&exe_dir).unwrap_or_else(|| exe_dir.clone())
    };
    let mut layout = Layout::resolve(true, &exe_dir, &data_override, portable);
    layout.resource_dir = resource_dir;
    let layout = Arc::new(layout);
    let _ = LOG_DIR.set(layout.data_dir.clone());
    install_startup_panic_hook();
    startup_log(&format!(
        "启动：exe={} res={} data={} web={}",
        exe_dir.display(),
        layout.resource_dir.display(),
        layout.data_dir.display(),
        layout.web_dir().display()
    ));
    // 主题来源优先级：环境变量（调试强制）> 数据库 settings.theme（用户保存）> light。
    // 关键：必须读数据库，否则用户选了 dark 重启后首屏 URL 和原生标题栏仍是浅色，
    // 前端 applyTheme 只改网页、改不了原生标题栏，就会出现「网页黑、表头白」。
    let env_theme = std::env::var("MAGIC_VIDEO_THEME").unwrap_or_default();
    let db_theme = {
        let db = layout.data_dir.join("library.db").to_string_lossy().to_string();
        let empty: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        magic_db::get_setting(&db, "theme", None, &empty)
            .ok().flatten().unwrap_or_default().trim().to_lowercase()
    };
    let theme = if env_theme == "light" || env_theme == "dark" {
        env_theme
    } else if db_theme == "light" || db_theme == "dark" {
        db_theme
    } else {
        "light".to_string()
    };
    let is_dark = magic_native::theme::is_dark(Some(&theme));
    DARK_THEME.store(is_dark, Ordering::Relaxed);
    let web_dir = Arc::new(layout.web_dir());
    // 进程内回环 HTTP：页面与缩略图同源加载。自定义 mv:// 协议在本机 WebView2
    // 不发起图片子资源请求，data URI 又会占住 UI 线程，只有本地 HTTP 两者都避开。
    let server = local_http::LocalServer::start((*web_dir).clone(), layout.data_dir.clone())
        .expect("启动本地 HTTP 服务失败");
    let cover_dir = Arc::new(layout.data_dir.join("covers"));
    let thumb_dir = Arc::new(layout.data_dir.join("thumbs"));
    let asset_cover_dir = Arc::new(layout.resource_dir.join("assets").join("covers"));

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // with_theme 让 tao 接管原生标题栏配色：系统偏好变化时 tao 会用 preferred_theme
    // 覆盖，不再把标题栏刷回白色（等价于 Python 版 hook is_dark_theme 的效果）。
    let window = WindowBuilder::new()
        .with_title("Magic Video")
        .with_window_icon(app_window_icon())
        .with_inner_size(tao::dpi::LogicalSize::new(1180.0, 780.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(960.0, 620.0))
        .with_theme(Some(if is_dark { tao::window::Theme::Dark } else { tao::window::Theme::Light }))
        .build(&event_loop)
        .expect("创建主窗口失败");

    // 窗口 HWND 就绪后、显示前同步原生标题栏（对应 main.py::sync_native_theme_before_show）。
    // Rust 直连 HWND，无需 Python 的 EnumWindows+反射补丁；失败静默降级。
    #[cfg(windows)]
    {
        let hwnd = window.hwnd();
        let _ = magic_native::win32::dwm::apply(hwnd, is_dark);
    }

    let theme_proxy = proxy.clone();
    let api = Arc::new(Api::new(layout.resource_dir.clone(), layout.data_dir.clone())
        .with_theme_sink(Arc::new(move |dark| {
            let _ = theme_proxy.send_event(UserEvent::ApplyTheme(dark));
        }))
        .with_thumb_http_base(server.base_url.clone()));
    let init_script = bridge::init_script().to_string();
    let wdir = Arc::clone(&web_dir);
    let cdir = Arc::clone(&cover_dir);
    let tdir = Arc::clone(&thumb_dir);
    let adir = Arc::clone(&asset_cover_dir);

    let mut builder = WebViewBuilder::new()
        .with_initialization_script(init_script)
        .with_custom_protocol("mv".into(), move |_id, request| {
            if request.uri().path().starts_with("/__thumb/") {
                serve_thumb(&tdir, request)
            } else if request.uri().path().starts_with("/__cover/") {
                serve_cover(&cdir, &adir, request)
            } else {
                serve_web(&wdir, request)
            }
        })
        .with_url(format!("{}/index.html?theme={}", server.base_url, theme))
        .with_ipc_handler({
            let api = Arc::clone(&api);
            let proxy: EventLoopProxy<UserEvent> = proxy.clone();
            move |request: Request<String>| {
                if let Some(req) = bridge::parse_request(request.body()) {
                    // 关键：DB / 扫描 / 图片处理都在工作线程跑，WebView2 的 UI 线程只负责
                    // 发请求与收 resolve 脚本。之前同步 dispatch 会直接卡住渲染线程，
                    // 表现为「数据很快但点击不丝滑、滚动和输入停顿」。
                    let api = Arc::clone(&api);
                    let proxy = proxy.clone();
                    std::thread::spawn(move || {
                        let (ok, value) = api.dispatch(&req.name, &req.args);
                        let script = bridge::resolve_script(req.id, ok, &value);
                        let _ = proxy.send_event(UserEvent::EvalScript(script));
                    });
                }
            }
        });
    if debug {
        builder = builder.with_devtools(true);
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "ios", target_os = "android"))]
    startup_log(&format!("创建 WebView2：url={}", server.base_url));
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "ios", target_os = "android"))]
    let webview = builder.build(&window).map_err(|e| {
        startup_log(&format!("WebView2 创建失败：{e}"));
        e
    })?;
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "ios", target_os = "android"))]
    startup_log("WebView2 创建成功，进入事件循环");
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "ios", target_os = "android"))]
    if debug {
        webview.open_devtools();
    }
    // 无鼠标诊断：--view=library / --view=posters，启动后直接切到指定页面。
    // 只用于自查，不影响正常使用；不移动光标、不改系统焦点。
    if let Some(view) = args.iter().find_map(|a| a.strip_prefix("--view=")) {
        let view_json = serde_json::json!(view).to_string();
        let script = format!(
            "setTimeout(function(){{ if (window.pywebview && window.pywebview.api) switchView({view_json}); }}, 1200);"
        );
        let _ = webview.evaluate_script(&script);
    }
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::EvalScript(script)) => {
                let _ = webview.evaluate_script(&script);
            }
            Event::UserEvent(UserEvent::ApplyTheme(dark)) => {
                DARK_THEME.store(dark, Ordering::Relaxed);
                // tao 接管标题栏：设置 preferred_theme 后，系统偏好变化也不会刷白。
                window.set_theme(Some(if dark { tao::window::Theme::Dark } else { tao::window::Theme::Light }));
                #[cfg(windows)]
                {
                    let hwnd = window.hwnd();
                    let _ = magic_native::win32::dwm::apply(hwnd, dark);
                }
            }
            _ => {}
        }
    });
}

/// 从 exe 所在目录向上查找含 web/index.html 的资源根（源码版手动双击 exe 的兜底）。
/// 纯函数：只做路径判断，不碰系统状态，便于单测逐路径断言。
fn find_resource_root(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    while let Some(dir) = cur {
        if dir.join("web").join("index.html").is_file() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

/// 自定义协议：把 mv://localhost/<path> 映射到 web/ 目录，防目录穿越。
fn serve_web(web_dir: &Path, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let uri = request.uri();
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let file = safe_join(web_dir, path);
    let (mime, body) = match file.and_then(|p| std::fs::read(&p).ok()) {
        Some(bytes) => (mime_for(path), bytes),
        None => (
            "text/plain; charset=utf-8".to_string(),
            format!("404 Not Found: {path}").into_bytes(),
        ),
    };
    Response::builder()
        .header(wry::http::header::CONTENT_TYPE, mime)
        .status(200)
        .body(Cow::Owned(body))
        .unwrap()
}

fn url_unescape(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn cover_bytes_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) { "image/jpeg" }
    else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) { "image/png" }
    else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") { "image/gif" }
    else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" { "image/webp" }
    else if bytes.starts_with(b"BM") { "image/bmp" }
    else { "application/octet-stream" }
}

/// 封面本地协议：只接受 `mv://localhost/__cover/<文件名>`，从数据目录或随包资产读取。
/// 查询串的 `v=` 只是浏览器缓存指纹，不参与路径解析。
fn serve_cover(cover_dir: &Path, assets_dir: &Path, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let raw = request.uri().path().trim_start_matches('/').strip_prefix("__cover/").unwrap_or("");
    let name = url_unescape(raw).unwrap_or_default();
    let file = if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        None
    } else {
        safe_join(cover_dir, &name)
            .filter(|p| p.is_file())
            .or_else(|| safe_join(assets_dir, &name).filter(|p| p.is_file()))
    };
    let (mime, body, status) = match file.and_then(|p| std::fs::read(&p).ok()) {
        Some(bytes) if !bytes.is_empty() => (cover_bytes_mime(&bytes).to_string(), bytes, 200),
        _ => (
            "text/plain; charset=utf-8".to_string(),
            format!("404 Cover Not Found: {name}").into_bytes(),
            404,
        ),
    };
    let cache = if status == 200 { "public, max-age=31536000, immutable" } else { "no-store" };
    Response::builder()
        .header(wry::http::header::CONTENT_TYPE, mime)
        .header(wry::http::header::CACHE_CONTROL, cache)
        .status(status)
        .body(Cow::Owned(body))
        .unwrap()
}

/// 展示用缩略图本地协议：只接受 `mv://localhost/__thumb/<文件名>`，从数据目录 thumbs 读取。
/// 文件由 cover_api::thumb_url 按「原图 mtime_ns + size」预生成，换图后 URL 指纹变化。
fn serve_thumb(thumb_dir: &Path, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let raw = request.uri().path().trim_start_matches('/').strip_prefix("__thumb/").unwrap_or("");
    let name = url_unescape(raw).unwrap_or_default();
    let file = if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        None
    } else {
        safe_join(thumb_dir, &name).filter(|p| p.is_file())
    };
    let (mime, body, status) = match file.and_then(|p| std::fs::read(&p).ok()) {
        Some(bytes) if !bytes.is_empty() => (cover_bytes_mime(&bytes).to_string(), bytes, 200),
        _ => (
            "text/plain; charset=utf-8".to_string(),
            format!("404 Cover Not Found: {name}").into_bytes(),
            404,
        ),
    };
    // 404 绝不能 immutable：之前路径写错时浏览器把 404 永久缓存，路径修好后仍显示破图。
    let cache = if status == 200 {
        "public, max-age=31536000, immutable"
    } else {
        "no-store"
    };
    Response::builder()
        .header(wry::http::header::CONTENT_TYPE, mime)
        .header(wry::http::header::CACHE_CONTROL, cache)
        .status(status)
        .body(Cow::Owned(body))
        .unwrap()
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for part in Path::new(rel).components() {
        match part {
            std::path::Component::Normal(p) => out.push(p),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

fn mime_for(path: &str) -> String {
    let ext = Path::new(path).extension().and_then(|s| s.to_str()).unwrap_or("");
    match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff" | "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Api 对拍入口：stdin 逐行 JSON {name,args}，stdout 逐行 {ok,value}。
/// 供 parity 脚本在隔离库上验证 Rust Api 与 Python Api 返回一致。
fn run_api_parity() -> wry::Result<()> {
    use std::io::{self, BufRead, Write};
    let data_override = std::env::var("MAGIC_VIDEO_DATA_DIR").unwrap_or_default();
    let data_dir = PathBuf::from(if data_override.is_empty() { "D:/magicvideo" } else { &data_override });
    let api = api::Api::new(PathBuf::from("."), data_dir);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let req: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => { let _ = writeln!(out, "{{}}"); continue; }
        };
        let name = req.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let args = req.get("args").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let (ok, value) = api.dispatch(name, &args);
        let result = serde_json::json!({ "ok": ok, "value": value });
        let _ = writeln!(out, "{}", serde_json::to_string(&result).unwrap());
    }
    Ok(())
}

/// 打包版自检（对齐 run.py::_selftest）：检查资源与数据目录，写 selftest.json。
fn run_selftest() -> wry::Result<()> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let data_override = std::env::var("MAGIC_VIDEO_DATA_DIR").unwrap_or_default();
    let res_override = std::env::var("MAGIC_VIDEO_RES_DIR").unwrap_or_default();
    let portable = exe_dir.join("portable.txt").exists();
    let mut layout = Layout::resolve(true, &exe_dir, &data_override, portable);
    // 与 GUI 启动同一套资源根解析：显式覆盖 > exe 旁 web/ > 向上找项目根。
    layout.resource_dir = if !res_override.is_empty() {
        PathBuf::from(res_override)
    } else {
        find_resource_root(&exe_dir).unwrap_or_else(|| exe_dir.clone())
    };
    // 打包产物的 data/ 是空目录，自检必须自己建库，否则 database 检查恒为 false。
    let _ = magic_db::init_db(&layout.db_path().to_string_lossy(), &config::defaults());
    let checks = serde_json::json!({
        "web_index": layout.web_dir().join("index.html").is_file(),
        "dictionary": layout.resource_dir.join("assets").join("data").join("aliases_builtin.json").is_file(),
        "database": layout.db_path().is_file(),
        "webview2": magic_native::win32::is_windows(),
    });
    let ok = checks.as_object().unwrap().values().all(|v| v.as_bool().unwrap_or(false));
    let report = serde_json::json!({
        "ok": ok,
        "version": env!("CARGO_PKG_VERSION"),
        "frozen": true,
        "resource_dir": layout.resource_dir.to_string_lossy(),
        "data_dir": layout.data_dir.to_string_lossy(),
        "checks": checks,
        "backend": "rust",
    });
    let _ = std::fs::create_dir_all(&layout.data_dir);
    let path = layout.data_dir.join("selftest.json");
    if let Ok(text) = serde_json::to_string_pretty(&report) {
        let _ = std::fs::write(&path, text);
    }
    println!("{}", serde_json::to_string(&report).unwrap());
    Ok(())
}

/// 守护入口：对齐 app/daemon.py::run_daemon —— 互斥体 → init_db → watcher 轮询 → 常驻。
fn run_daemon_entry() -> wry::Result<()> {
    use magic_watcher::{Status, Watcher};
    use std::sync::atomic::Ordering;
    use std::thread;
    use std::time::Duration;

    if !magic_native::win32::instance::acquire_daemon() {
        return Ok(());
    }

    // 数据目录解析（守护进程不继承 GUI 覆盖，仍读取 MAGIC_VIDEO_DATA_DIR / portable）。
    let exe_dir = std::env::current_exe()
        .ok().and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let data_override = std::env::var("MAGIC_VIDEO_DATA_DIR").unwrap_or_default();
    let portable = exe_dir.join("portable.txt").exists();
    let layout = Layout::resolve(true, &exe_dir, &data_override, portable);
    let db_path = layout.db_path().to_string_lossy().to_string();
    // daemon 日志落文件，不再写 stderr：release 版是 GUI 子系统，stderr 无处可见；
    // 即使 dev 有控制台，后台进程也不该把日志混进用户看到的命令行窗口。
    let daemon_log = |msg: &str| {
        use std::io::Write;
        let logs = layout.data_dir.join("logs");
        let _ = std::fs::create_dir_all(&logs);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs.join("daemon.log"))
        {
            let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(f, "[{}] {}", ts, msg);
        }
    };

    // 默认设置与 Python config.DEFAULTS 全量对齐（INSERT OR IGNORE 幂等）。
    let defaults = config::defaults();
    if let Err(e) = magic_db::init_db(&db_path, &defaults) {
        daemon_log(&format!("[daemon] init_db 失败：{e}"));
        return Ok(());
    }

    let mut watcher = Watcher::new(db_path.clone());
    let stop = watcher.stop_handle();
    let mut active_file: Option<i64> = None;
    let mut cached_hwnd: isize = 0;

    // Ctrl+C / 退出信号：置 stop，让循环自己收尾（写 ended_at）。
    let stop_ctrlc = stop.clone();
    let _ = ctrlc_handler(move || { stop_ctrlc.store(true, Ordering::Relaxed); });

    // 心跳：主窗口通过 settings.daemon_heartbeat 判断守护存活（三进程只通过库通信）。
    let _ = magic_db::set_setting(&db_path, "daemon_stop_request", "0");
    let heart = |value: &str| {
        let _ = magic_db::set_setting(&db_path, "daemon_heartbeat", value);
    };
    daemon_log(&format!("[daemon] watcher 启动，db={}", db_path));
    while !stop.load(Ordering::Relaxed) {
        // 主窗口请求停止：置 stop 让循环收尾。
        let stop_req = magic_db::get_int(&db_path, "daemon_stop_request", 0, &defaults).unwrap_or(0);
        if stop_req == 1 { stop.store(true, Ordering::Relaxed); break; }
        heart(&format!("{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()));
        let interval = magic_db::get_int(&db_path, "poll_interval_sec", 3, &defaults).unwrap_or(3).max(1) as u64;
        let recording = magic_db::get_int(&db_path, "recording_enabled", 1, &defaults).unwrap_or(1);
        if recording == 0 {
            let _ = watcher.close_session();
            active_file = None;
        } else {
            let status_json = magic_native::win32::potplayer_win::read_status(cached_hwnd);
            if let Some(status) = Status::from_json(&status_json) {
                cached_hwnd = status_json.get("hwnd").and_then(|v| v.as_i64()).unwrap_or(0) as isize;
                // media_name → file_id（优先中文名/推断名/文件名精确匹配）。
                let file_id = resolve_media_id(&db_path, &status.media_name);
                match file_id {
                    Some(fid) if Some(fid) != active_file => {
                        let _ = watcher.close_session();
                        if watcher.open_session(fid, &status).is_ok() {
                            active_file = Some(fid);
                        }
                    }
                    Some(_) => { if let Err(e) = watcher.write_progress(&status) { watcher.last_error = e; } }
                    None => { let _ = watcher.close_session(); active_file = None; }
                }
            } else {
                let _ = watcher.close_session();
                active_file = None;
            }
        }
        // 可中断等待：stop 一置位立即退出，不等满一轮。
        for _ in 0..interval * 10 {
            if stop.load(Ordering::Relaxed) { break; }
            thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = watcher.close_session();
    let _ = magic_db::set_setting(&db_path, "daemon_heartbeat", "0");
    daemon_log("[daemon] watcher 退出");
    Ok(())
}

/// media_name → media_files.id：精确匹配 title_cn/title_guess/filename（去扩展名）。
fn resolve_media_id(db_path: &str, media_name: &str) -> Option<i64> {
    if media_name.is_empty() { return None; }
    let stem = std::path::Path::new(media_name).file_stem().and_then(|s| s.to_str()).unwrap_or(media_name);
    let rows = magic_db::rows(
        db_path,
        "SELECT id FROM media_files WHERE title_cn=? OR title_guess=? OR filename=? OR filename=? LIMIT 1",
        &[serde_json::json!(media_name), serde_json::json!(media_name),
          serde_json::json!(media_name), serde_json::json!(stem)],
    ).ok()?;
    rows.first().and_then(|r| r.get("id")).and_then(|v| v.as_i64())
}

/// Ctrl+C 处理：用 signal-hook 不可用时的轮询兜底（这里仅注册一次空实现，主循环已靠 stop 信号）。
fn ctrlc_handler<F: Fn() + Send + 'static>(_f: F) -> Result<(), ()> {
    // TODO(task 58)：打包版接 signal-hook 或 Win32 SetConsoleCtrlHandler。
    // 当前主循环靠托盘/父进程置 stop；守护无托盘时由进程退出自然结束。
    Ok(())
}

/// 远程服务入口占位：任务 56 迁移 HTTP 服务后接入。
fn run_remote_entry() -> wry::Result<()> {
    eprintln!("[magic-video] --remote-server: 远程服务迁移中（任务 56），当前空转退出");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn cover_protocol_serves_local_image() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("magic-cover-route-{stamp}"));
        let cover_dir = root.join("covers");
        let asset_dir = root.join("assets");
        std::fs::create_dir_all(&cover_dir).unwrap();
        std::fs::create_dir_all(&asset_dir).unwrap();
        let bytes = vec![0xff, 0xd8, 0xff, 0x00, 0x01];
        std::fs::write(cover_dir.join("abc.jpg"), &bytes).unwrap();
        let req = Request::builder()
            .uri("mv://localhost/__cover/abc.jpg?v=123")
            .body(Vec::new())
            .unwrap();
        let resp = serve_cover(&cover_dir, &asset_dir, req);
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.headers().get(wry::http::header::CONTENT_TYPE).unwrap(), "image/jpeg");
        assert_eq!(resp.headers().get(wry::http::header::CACHE_CONTROL).unwrap(),
            "public, max-age=31536000, immutable");
        assert_eq!(resp.body().to_vec(), bytes);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cover_protocol_rejects_traversal() {
        let req = Request::builder()
            .uri("mv://localhost/__cover/%2E%2E%2Fsecret.jpg")
            .body(Vec::new())
            .unwrap();
        let resp = serve_cover(Path::new("."), Path::new("."), req);
        assert_eq!(resp.status().as_u16(), 404);
    }

    #[test]
    fn find_resource_root_walks_up_to_project_root() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("magic-res-root-{stamp}"));
        let exe_dir = root.join("target").join("release");
        std::fs::create_dir_all(&exe_dir).unwrap();
        // 只有项目根的 web/index.html 存在，exe 旁边没有
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web").join("index.html"), b"ok").unwrap();
        assert_eq!(find_resource_root(&exe_dir), Some(root.clone()));
        // exe 旁已有 web/index.html 时优先用自身（打包版场景）
        std::fs::create_dir_all(exe_dir.join("web")).unwrap();
        std::fs::write(exe_dir.join("web").join("index.html"), b"packed").unwrap();
        assert_eq!(find_resource_root(&exe_dir), Some(exe_dir.clone()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn find_resource_root_returns_none_when_no_web_anywhere() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("magic-no-web-{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(find_resource_root(&root), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
