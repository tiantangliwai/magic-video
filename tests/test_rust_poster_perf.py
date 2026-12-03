"""Rust 剧集墙 / 封面链路的静态回归契约。

这几个坑都曾造成「页面十几秒」或「海报全是占位图」，且都是静默回归：
接口仍返回 200、卡片仍渲染，只是内容不对或慢。用静态断言守住关键实现口径，
避免以后改 Rust 时又把 Python 版已验证过的优化丢掉。
"""
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RUST = ROOT / "rust" / "crates"


def read(rel: str) -> str:
    return (RUST / rel).read_text(encoding="utf-8")


class RustPosterContractTests(unittest.TestCase):

    def test_cover_data_uris_returns_title_keyed_dict(self):
        api = read("magic-app/src/api.rs")
        block = api[api.index("fn cover_data_uris"):]
        block = block[:block.index("\n    fn ")]
        # 对齐 Python：直接返回 {title: data_uri}，不能再包 {"ok":..,"uris":..}
        self.assertIn("(true, uris)", block)
        self.assertNotIn('"uris": uris', block)
        cover = read("magic-app/src/cover_api.rs")
        self.assertIn('out.insert(title.clone(), Value::String(u.clone()))', cover)

    def test_cover_decode_uses_magic_bytes_not_extension(self):
        cover = read("magic-app/src/cover_api.rs")
        # 封面缓存文件名统一 .jpg，但内容可能是 PNG/WebP；必须按魔数解码
        self.assertIn("image::load_from_memory(&bytes)", cover)
        self.assertNotIn("image::open(&resolved)", cover)

    def test_cover_entries_from_subjects_and_assets(self):
        cover = read("magic-app/src/cover_api.rs")
        self.assertIn("FROM subjects WHERE COALESCE(cover_local,'')<>''", cover)
        self.assertIn('index.json', cover)

    def test_watched_matches_reuses_anchor_index(self):
        poster = read("magic-app/src/poster_api.rs")
        fn = poster[poster.index("fn watched_matches"):]
        fn = fn[:fn.index("\nfn ")]
        self.assertIn("build_anchor_index(&media)", fn)
        self.assertIn("match_files_with_anchor", fn)
        self.assertNotIn("match_files(&name, &media)", fn)

    def test_match_files_exposes_anchor_reuse(self):
        watchlist = read("magic-watchlist/src/lib.rs")
        self.assertIn("pub fn match_files_with_anchor", watchlist)
        self.assertIn("pub fn build_anchor_index", watchlist)

    def test_poster_wall_has_data_fingerprint_cache(self):
        poster = read("magic-app/src/poster_api.rs")
        self.assertIn("wall_cache::fingerprint", poster)
        self.assertIn("wall_cache::get", poster)
        self.assertIn("wall_cache::put", poster)
        cache = read("magic-app/src/wall_cache.rs")
        self.assertIn("FROM media_files", cache)
        self.assertIn("FROM watched_list", cache)
        # 铁律：缓存指纹绝不能用 mtime（守护每 3 秒写进度会永远击穿）
        self.assertNotIn("modified()", cache)

    def test_watchlist_items_reuses_anchor(self):
        """追剧列表 874 条 × 2105 行索引：整批只建一次，35s → 1.7s。"""
        watchlist = read("magic-watchlist/src/lib.rs")
        fn = watchlist[watchlist.index("pub fn items("):]
        fn = fn[:fn.index("\n/// ", 10)] if "\n/// " in fn[10:] else fn
        self.assertIn("let anchor = build_anchor_index(media)", fn)
        self.assertIn("match_files_with_anchor(&title, media, &anchor)", fn)
        self.assertNotIn("match_files(&title, media)", fn)

    def test_series_tree_is_cached_by_data_fingerprint(self):
        """首页 / 继续观看 / 已看完 / 剧集墙共用剧集树，首建 2.5s 不能每次重算。"""
        service = read("magic-app/src/service_api.rs")
        self.assertIn("pub fn build_series_tree_cached", service)
        self.assertIn('wall_cache::get("series_tree"', service)
        self.assertIn('wall_cache::put(&ctx.path, &fp, "series_tree"', service)
        # 缓存函数体不能递归调用自己
        fn = service[service.index("pub fn build_series_tree_cached"):]
        fn = fn[:fn.index("\n}\n") + 2]
        self.assertIn("let v = build_series_tree(ctx)", fn)

    def test_process_status_registered(self):
        """后台进程页原先永远停在「检测中…」：Rust 必须返回完整状态结构。"""
        api = read("magic-app/src/api.rs")
        self.assertIn('"process_status" => self.process_status()', api)
        self.assertIn("fn process_status(&self)", api)
        for key in ('"daemon"', '"covers"', '"cover_dir"', '"snapshot"', '"remote"'):
            self.assertIn(key, api)

    def test_release_build_has_devtools_feature(self):
        """wry 的 open_devtools 只在 debug_assertions 或 devtools feature 下存在；
        缺 feature 时 release 构建会静默失败、产物停留在旧版本。"""
        cargo = read("magic-app/Cargo.toml")
        self.assertIn('features = ["devtools"]', cargo)
        main = read("magic-app/src/main.rs")
        self.assertIn("webview.open_devtools()", main)

    def test_native_title_bar_follows_app_theme(self):
        """原生标题栏白条回归：必须建窗读 DB 主题 + tao 接管 preferred_theme。

        Python 版 hook is_dark_theme 防系统偏好把标题栏刷白；Rust 版等价手段是
        with_theme + set_theme。只手写 DWM 属性会被 tao 的系统偏好事件覆盖。
        """
        main = read("magic-app/src/main.rs")
        # 建窗前从数据库读用户保存的主题（不是只读环境变量）
        self.assertIn('get_setting(&db, "theme"', main, "建窗必须读数据库主题")
        self.assertIn('env_theme == "light" || env_theme == "dark"', main)
        # tao 接管标题栏：建窗 with_theme + 切换 set_theme
        self.assertIn(".with_theme(Some(", main, "建窗必须设 preferred_theme")
        self.assertIn("window.set_theme(Some(", main, "切主题必须同步 tao 标题栏")
        self.assertIn("tao::window::Theme::Dark", main)
        # DWM 自定义颜色仍保留（对齐 Python 配色）
        self.assertIn("win32::dwm::apply", main)


if __name__ == "__main__":
    unittest.main()
