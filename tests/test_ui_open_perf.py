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

    def test_ipc_dispatch_does_not_block_webview_thread(self):
        main = read("rust/crates/magic-app/src/main.rs")
        handler = main[main.index(".with_ipc_handler"):main.index("if debug {")]
        self.assertIn("std::thread::spawn", handler)
        self.assertIn("api.dispatch", handler)
        api = read("rust/crates/magic-app/src/api.rs")
        self.assertIn("sync_ctx: super::sync_api::SyncCtx", api)
        self.assertIn("dispatch(&self.sync_ctx", api)
        self.assertNotIn("SyncCtx::new(&self.data_dir)", api)

    def test_cover_uses_thumbnail_protocol_not_original_bytes(self):
        main = read("rust/crates/magic-app/src/main.rs")
        self.assertIn('"/__thumb/"', main)
        self.assertIn("fn serve_thumb(", main)
        cover = read("rust/crates/magic-app/src/cover_api.rs")
        fn = cover[cover.index("pub fn data_uris("):cover.index("/// 去掉季标记后缀")]
        self.assertIn("thumb_url(&name", fn)
        self.assertIn("THUMB_MAX_EDGE", cover)
        self.assertIn("JpegEncoder::new_with_quality(&mut buf, 80)", cover)

    def test_cover_uses_local_protocol_not_base64(self):
        main = read("rust/crates/magic-app/src/main.rs")
        self.assertIn('"/__cover/"', main)
        self.assertIn("fn serve_cover(", main)
        self.assertIn("CACHE_CONTROL", main)
        cover = read("rust/crates/magic-app/src/cover_api.rs")
        fn = cover[cover.index("pub fn data_uris("):cover.index("/// 去掉季标记后缀")]
        self.assertIn("cover_url(&name", fn)
        self.assertNotIn("thumb_data_uri", fn)
        self.assertNotIn("data:image/jpeg;base64", fn)
        url_fn = cover[cover.index("fn cover_url("):cover.index("/// 缩略图 data URI")]
        self.assertIn("mv://localhost/__cover/", url_fn)


if __name__ == "__main__":
    unittest.main()
