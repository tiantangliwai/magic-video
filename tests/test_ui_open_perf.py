"""页面打开耗时的静态回归契约。

用户实测「看过的列表 >2s、媒体库到图片完成 ~15s」。后端接口已进毫秒级后，
剩余瓶颈在 WebView：base64 封面过 IPC、列表等封面/标注才首屏渲染、重复进页面
重新拉全量。这里守住两处关键实现，避免以后静默回退。
"""
import unittest
from pathlib import Path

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
        js = read("web/app.js")
        fn = function_block(js, "async function renderWatched()")
        # 页面骨架必须在任何 await 数据之前出现
        self.assertLess(fn.index("setContent("), fn.index("await Promise.all"))
        # 封面/标注都不能阻塞首屏；必须异步补画
        self.assertNotIn("await coverUris", fn)
        self.assertLess(fn.index("renderWatchedRows();"), fn.index("await call('get_work_meta'"))
        self.assertIn("void coverUris", fn)
        self.assertIn("void (async () =>", fn)
        # 表格模式不发封面请求
        self.assertIn("if (!cards) return;", fn)

    def test_watchlist_reuses_last_full_data(self):
        js = read("web/app.js")
        self.assertIn("let watchlistCache", js)
        fn = function_block(js, "async function renderWatchlist()")
        self.assertIn("watchlistCache.data", fn)
        self.assertIn("renderWatchlistRows();", fn)
        load = function_block(js, "async function loadWatchlist()")
        self.assertIn("watchlistCache = { data, at: Date.now(), fp }", load)
        self.assertIn("void loadWatchlist()", fn)  # 缓存先上屏，后台刷新不阻塞点击

    def test_watched_list_reuses_last_full_data(self):
        js = read("web/app.js")
        fn = function_block(js, "async function renderWatched()")
        self.assertIn("watchedCache.data", fn)
        self.assertIn("watchedFingerprint", fn)
        self.assertIn("if (!cached) await dataPromise", fn)
        self.assertIn("patchCardCovers", fn)

    def test_cover_cache_is_warmed_after_first_paint(self):
        js = read("web/app.js")
        self.assertIn("async function warmCoverCache()", js)
        init = function_block(js, "async function init()")
        self.assertLess(init.index("await refresh()"), init.index("void warmCoverCache()"))
        warm = function_block(js, "async function warmCoverCache()")
        self.assertIn("call('get_poster_wall'", warm)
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


if __name__ == "__main__":
    unittest.main()
