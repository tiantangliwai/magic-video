"""页面打开耗时的静态回归契约。

用户实测「看过的列表 >2s、媒体库到图片完成 ~15s」。后端接口已进毫秒级后，
剩余瓶颈在 WebView：base64 封面过 IPC、列表等封面/标注才首屏渲染、重复进页面
重新拉全量。这里守住两处关键实现，避免以后静默回退。
"""
import unittest
from pathlib import Path
from .frontend_source import frontend_js

ROOT = Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


def function_block(text: str, marker: str) -> str:
    start = text.index(marker)
    end = text.find("\nasync function ", start + len(marker))
    if end < 0:
        end = text.find("\nfunction ", start + len(marker))
    return text[start:end if end > 0 else None]


class UiOpenPerfContractTests(unittest.TestCase):
    def test_watched_list_paints_before_covers_and_meta(self):
        src = read("web-react/src/views/Watched.tsx")
        fn = src[src.index("export function WatchedView()"):]
        self.assertIn("if (!keyword && cache.data)", fn)  # 缓存首帧先上屏
        self.assertIn("Promise.all([", fn)
        self.assertIn("get_work_meta", fn)
        self.assertIn("coverUris(", fn)
        # 首屏表格模式不拉封面
        self.assertIn("if (viewMode === 'cards') {", fn)

    def test_watchlist_reuses_last_full_data(self):
        src = read("web-react/src/views/Watchlist.tsx")
        self.assertIn("let cache", src)
        self.assertIn("cache.data", src)
        self.assertIn("setItems(", src)
        self.assertIn("cache = { data, fp: fingerprint(data) }", src)
        self.assertIn("void load(keyword)", src)  # 缓存先上屏，后台刷新不阻塞点击

    def test_watched_list_reuses_last_full_data(self):
        src = read("web-react/src/views/Watched.tsx")
        self.assertIn("cache.data", src)
        self.assertIn("fingerprint(", src)
        self.assertIn("if (!keyword && cache.data)", src)
        self.assertIn("coverUris(titles, (p)", src)

    def test_cover_cache_is_warmed_after_first_paint(self):
        js = frontend_js()
        self.assertIn("useEffect(() => { void warmCoverCache(); }, [])", js)
        warm = read("web-react/src/utils/covers.ts")
        self.assertIn("call<any>('get_poster_wall'", warm)
        self.assertIn("await coverUris(titles)", warm)

    def test_ipc_dispatch_does_not_block_webview_thread(self):
        main = read("rust/crates/magic-app/src/main.rs")
        handler = main[main.index(".with_ipc_handler"):main.index("if debug {")]
        self.assertIn("std::thread::spawn", handler)
        self.assertIn("api.dispatch", handler)
        api = read("rust/crates/magic-app/src/api.rs")
        self.assertIn("sync_ctx: super::sync_api::SyncCtx", api)
        self.assertIn("dispatch(&self.sync_ctx", api)
        self.assertNotIn("SyncCtx::new(&self.data_dir)", api)

    def test_boot_prewarm_is_background_and_parallel(self):
        api = read("rust/crates/magic-app/src/api.rs")
        new_fn = api[api.index("pub fn new("):api.index("pub fn with_theme_sink")]
        # Api::new 同步段只留 init_db + 词典，4 项聚合不能在窗口创建前同步跑。
        self.assertNotIn("build_series_tree_cached(&dbctx)", new_fn.split("#[cfg(not(test))]")[0])
        # 后台预热：三路独立聚合并行，剧集墙等剧集树 join 后再跑（树只构建一次）。
        self.assertIn("std::thread::spawn(move || {", new_fn)
        self.assertIn("let d_tree = data_dir.clone();", new_fn)
        self.assertIn("build_series_tree_cached(&dbctx)", new_fn)
        # 三个 handle 各自 join：证明是三路并发而非顺序执行
        self.assertEqual(new_fn.count("let h_") >= 3, True)
        self.assertIn("h_tree.join()", new_fn)
        self.assertLess(new_fn.index("h_tree.join()"), new_fn.index("\"get_poster_wall\", &[json!({"))
        self.assertIn("h_watch.join()", new_fn)
        self.assertIn("h_misc.join()", new_fn)

    def test_cover_uses_thumbnail_cache_not_original_bytes(self):
        cover = read("rust/crates/magic-app/src/cover_api.rs")
        fn = cover[cover.index("pub fn data_uris("):cover.index("/// 去掉季标记后缀")]
        # 展示链路走进程内 HTTP 回环短 URL；旧 mv:// 协议与 data URI 都不再是首选。
        self.assertIn("thumb_http_url(&name", fn)
        self.assertNotIn("thumb_url(&name", fn)
        self.assertIn("THUMB_MAX_EDGE", cover)
        self.assertIn("JpegEncoder::new_with_quality(&mut buf, 80)", cover)
        # thumb_http_url 内部 join("thumbs")，这里必须传 data_dir；传 thumbs_dir 会落进双层目录，
        # 磁盘缩略图永远读不到 → 媒体库整墙破图（2026-12-03 实测回归）。
        api = read("rust/crates/magic-app/src/api.rs")
        self.assertIn("&self.thumb_http_base", api)
        self.assertNotIn("&self.assets_cover_dir(), &self.thumbs_dir())", api)

    def test_cover_display_uses_loopback_http_thumb_url(self):
        main = read("rust/crates/magic-app/src/main.rs")
        self.assertIn("mod local_http;", main)
        self.assertIn("LocalServer::start", main)
        self.assertIn('.with_url(format!("{}/index.html?theme={}"', main)
        local = read("rust/crates/magic-app/src/local_http.rs")
        self.assertIn('TcpListener::bind("127.0.0.1:0")', local)
        self.assertIn('strip_prefix("__thumb/")', local)
        self.assertIn('"no-store"', local)
        cover = read("rust/crates/magic-app/src/cover_api.rs")
        fn = cover[cover.index("pub fn thumb_http_url("):cover.index("/// 兼容回退")]
        self.assertIn("ensure_thumb_file(", fn)
        self.assertIn('"{}/__thumb/{}?v={}"', fn)
        data_uris = cover[cover.index("pub fn data_uris("):cover.index("/// 去掉季标记后缀")]
        self.assertIn("thumb_http_url(&name", data_uris)
        self.assertIn("base_url.trim().is_empty()", data_uris)
        self.assertNotIn("cover_url(&name", data_uris)

    def test_playback_progress_auto_refreshes(self):
        # 用户反馈：正在播放的进度、继续观看的进度只有手动刷新才更新。
        # 修复：store 3 秒轮询同步完整 playerStatus 给订阅者；Home 用 playerStatus
        # 渲染进度条；Home/Continue 按 8 秒轮询 get_continue_watching（守护 3 秒写库）。
        store = read("web-react/src/state/store.tsx")
        self.assertIn("playerStatus: any;", store)
        self.assertIn("const [playerStatus, setPlayerStatus]", store)
        self.assertIn("setPlayerStatus((prev) =>", store)
        chip = store[store.index("const updatePlayerChip"):store.index("const refreshDaemon")]
        self.assertIn("position_ms", chip)
        self.assertIn("percent", chip)
        self.assertIn("setPlayerStatus(", chip)
        self.assertIn("updatePlayerChip(), 3000", store)

        home = read("web-react/src/views/Home.tsx")
        self.assertIn("playerStatus: st", home)
        self.assertNotIn("call('get_player_status')", home)  # 不再单次拉取
        self.assertIn("get_continue_watching", home)
        self.assertIn("setInterval(() => load(false), 8000)", home)

        cont = read("web-react/src/views/Continue.tsx")
        self.assertIn("get_continue_watching", cont)
        self.assertIn("setInterval(load, 8000)", cont)


if __name__ == "__main__":
    unittest.main()
