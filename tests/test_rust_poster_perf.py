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


if __name__ == "__main__":
    unittest.main()
