"""Rust 迁移阶段 6：magic-watchlist 扩展与切换层的回归契约。

守护：
1. app/magic_watchlist.pyd 可加载且导出全部 13 个函数；
2. 纯字符串 / 分段解析与 Python 一致；
3. DB CRUD 在隔离库上对齐；
4. 切换层默认纯 Python、启用走 Rust、.pyd 缺失降级。

不碰真实库：DB 操作全部在 IsolatedDbTestCase 的临时库上。
"""
from __future__ import annotations

import importlib.util
import tempfile
import unittest
import unittest.mock as mock
from pathlib import Path

from tests.base import IsolatedDbTestCase

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_watchlist.pyd"

REQUIRED = [
    "clean_line", "parse_sections", "preview", "match_files", "import_text",
    "add", "set_downloaded", "rename", "remove", "move", "move_top",
    "media_haystacks", "items",
]


def _load_rust():
    spec = importlib.util.spec_from_file_location("magic_watchlist", PYD)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@unittest.skipUnless(PYD.exists(), "magic_watchlist.pyd 未编译")
class MagicWatchlistTests(IsolatedDbTestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()
        from app import watchlist
        cls.py = watchlist

    def test_01_exports_all(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_parse_sections_align(self):
        text = "已下载：\n葬送的芙莉莲\n葬送的芙莉莲\n\n未下载：\n致命的顺从\n"
        py = self.py.parse_sections(text)
        ru = [dict(x) for x in self.rust.parse_sections(text)]
        self.assertEqual(py, ru)
        self.assertEqual(2, len(ru))

    def test_03_preview_align(self):
        text = "已下载：\nA\n\n未下载：\nB\nC\n"
        self.assertEqual(dict(self.py.preview(text)), dict(self.rust.preview(text)))

    def test_04_clean_line_align(self):
        for s in ["  1. 标题  ", "【番剧】Re：Zero", "ＡＢＣ", ""]:
            self.assertEqual(self.py.clean_line(s), self.rust.clean_line(s))

    def test_05_db_crud_on_temp_db(self):
        from app import config, db
        with tempfile.TemporaryDirectory(prefix="wl-test-") as td:
            p = Path(td) / "l.db"
            defaults = {str(k): v for k, v in config.DEFAULTS.items()}
            with mock.patch.object(config, "DB_PATH", p):
                db._INITIALIZED = False
                db._WAL_READY = None
                # Rust add
                r = self.rust.add(str(p), "新番", False, defaults)
                self.assertTrue(r["ok"])
                self.assertEqual(1, r["order"])
            with mock.patch.object(config, "DB_PATH", p):
                db._INITIALIZED = False
                rows = db.rows("SELECT id, title, downloaded, sort_order FROM watchlist")
            self.assertEqual(1, len(rows))
            self.assertEqual("新番", rows[0]["title"])

            with mock.patch.object(config, "DB_PATH", p):
                r = self.rust.set_downloaded(str(p), rows[0]["id"], True)
                self.assertEqual(1, r["downloaded"])
                r = self.rust.rename(str(p), rows[0]["id"], "  改名  ")
                self.assertEqual("改名", r["title"])
                r = self.rust.move_top(str(p), rows[0]["id"])
                self.assertTrue(r["ok"])

    def test_06_import_text_on_temp_db(self):
        from app import config, db
        with tempfile.TemporaryDirectory(prefix="wl-test-") as td:
            p = Path(td) / "l.db"
            defaults = {str(k): v for k, v in config.DEFAULTS.items()}
            text = "已下载：\n福星小子\n\n未下载：\n进击的巨人\n"
            r = self.rust.import_text(str(p), text, False, defaults)
            self.assertTrue(r["ok"])
            self.assertEqual(2, r["added"])

    def test_06b_items_align_on_temp_db(self):
        from app import config, db, blacklist
        with tempfile.TemporaryDirectory(prefix="wl-items-") as td:
            p = Path(td) / "l.db"
            defaults = {str(k): v for k, v in config.DEFAULTS.items()}
            conn = __import__("sqlite3").connect(str(p))
            conn.executescript(db.SCHEMA)
            conn.commit()
            conn.close()
            with mock.patch.object(config, "DB_PATH", p):
                db._INITIALIZED = False
                db._WAL_READY = None
                db.init_db()
                now = db.now()
                db.execute("INSERT INTO watchlist(title,downloaded,sort_order,source,created_at,updated_at) VALUES ('葬送的芙莉莲',1,1,'manual',?,?)", (now, now))
                db.execute("INSERT INTO watchlist(title,downloaded,sort_order,source,created_at,updated_at) VALUES ('棺姬嘉依卡',0,2,'manual',?,?)", (now, now))
                db.execute("INSERT INTO media_files(path,filename,size,title_guess,title_cn,season_no,episode_no) VALUES (?,?,?,?,?,?,?)",
                           ("D:/a/Frieren.S01E01.mkv", "Frieren.S01E01.mkv", 1000, "Frieren", "葬送的芙莉莲", 1, 1))
                blacklist._CLAUSE_CACHE.clear()
                py = self.py.items("")
                state = blacklist._state()
                media = self.rust.media_haystacks(str(p), state, defaults)
            ru = self.rust.items(str(p), "", media, defaults)
            self.assertTrue(ru["ok"])
            self.assertEqual(py["total"], ru["total"])
            self.assertEqual(py["downloaded"], ru["downloaded"])
            self.assertEqual(py["pending"], ru["pending"])
            self.assertEqual(py["matched"], ru["matched"])
            self.assertEqual([i["title"] for i in py["items"]], [i["title"] for i in ru["items"]])


class WatchlistSwitchTests(unittest.TestCase):
    def test_07_proxy_reexports(self):
        import app.watchlist_rs as proxy
        for name in ("parse_sections", "preview", "add", "set_downloaded", "rename",
                     "remove", "move", "move_top", "import_text", "match_files",
                     "media_index", "items", "MAX_FILES_PER_ITEM"):
            self.assertTrue(hasattr(proxy, name), f"代理缺少: {name}")

    def test_08_items_uses_rust_when_enabled(self):
        """Rust 模式下 items 走 Rust：代理注入的 media 来自 Rust media_haystacks。"""
        import app.watchlist_rs as proxy
        if not PYD.exists():
            self.skipTest("magic_watchlist.pyd 未编译")
        stub = mock.MagicMock()
        calls = []

        def fake_media(*a, **kw):
            calls.append("media_haystacks")
            return []

        def fake_items(*a, **kw):
            calls.append("items")
            return {"ok": True, "items": [], "total": 0, "downloaded": 0, "pending": 0, "matched": 0}

        stub.media_haystacks = fake_media
        stub.items = fake_items
        from app import blacklist
        with mock.patch.object(proxy, "_rust", stub), \
             mock.patch.object(blacklist, "_state", lambda: {"keywords": [], "norm": [], "paths": [], "enabled": False}):
            r = proxy.items("x")
        self.assertEqual(["media_haystacks", "items"], calls)
        self.assertTrue(r["ok"])

    def test_09_items_falls_back_without_pyd(self):
        """.pyd 缺失时 items 转发 Python 原模块。"""
        import app.watchlist_rs as proxy
        py_items = proxy._py.items
        with mock.patch.object(proxy, "_rust", None), \
             mock.patch.object(proxy._py, "items", lambda kw="": {"ok": True, "items": [], "total": -1,
                                                                  "downloaded": 0, "pending": 0, "matched": 0}):
            r = proxy.items("x")
        self.assertEqual(-1, r["total"])


if __name__ == "__main__":
    unittest.main()
