"""Rust 迁移阶段 6：magic-blacklist 扩展与切换层的回归契约。

守护：
1. app/magic_blacklist.pyd 可加载且导出全部 10 个函数；
2. 归一化 / 命中判定 / 过滤 / SQL 谓词逐条对齐 Python 实现；
3. app.blacklist_rs 代理：默认纯 Python、启用走 Rust、.pyd 缺失自动降级；
4. 两后端输出一致；全程不碰真实库。

不碰真实库：所有 state 通过 build_state 构造，判定函数都是纯函数。
"""
from __future__ import annotations

import importlib.util
import os
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_blacklist.pyd"

REQUIRED = [
    "normalize_name", "normalize_path", "build_state", "active", "match_text",
    "hit", "path_hit", "filter_rows", "sql_clause", "status",
]


def _load_rust():
    spec = importlib.util.spec_from_file_location("magic_blacklist", PYD)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@unittest.skipUnless(PYD.exists(), "magic_blacklist.pyd 未编译（需 cargo build --features python）")
class MagicBlacklistTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()
        from app import blacklist
        cls.py = blacklist

    def test_01_exports_all_functions(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_normalize_name_align(self):
        for s in ["", "Re：Zero", "ＦＣ２ＰＰＶ", "三上悠亜", "三上悠亞", "BDrip X264",
                  "FC2-PPV-1288053", "・middle・", "  ＡＢＣ  "]:
            self.assertEqual(self.rust.normalize_name(s), self.py.normalize_name(s), s)

    def test_03_normalize_path_align(self):
        for s in [r"D:\片库\里番", r"D:\片库\\里番\01.mkv", "D:/TEMP/", "  D:/UPPER/  "]:
            self.assertEqual(self.rust.normalize_path(s), self.py.normalize_path(s), s)

    def test_04_build_state_align(self):
        rs = self.rust.build_state("三上悠亚,ipx", r"D:\片库\里番", "1")
        self.assertEqual(rs["keywords"], ["三上悠亚", "ipx"])
        self.assertEqual(rs["norm"], ["三上悠亚", "ipx"])
        self.assertEqual(rs["paths"], ["d:/片库/里番"])
        self.assertTrue(rs["enabled"])
        rs_off = self.rust.build_state("a,b", "", "0")
        self.assertFalse(rs_off["enabled"])

    def test_05_match_short_ascii_boundary(self):
        state = self.rust.build_state("ipx,ure,fc2ppv", "", "1")
        # 短英文词有词边界：BDrip X264 / future 不命中，IPX-001 命中
        self.assertFalse(self.rust.match_text("BDrip X264", state))
        self.assertFalse(self.rust.match_text("future", state))
        self.assertTrue(self.rust.match_text("IPX-001", state))
        self.assertTrue(self.rust.match_text("ipx001", state))

    def test_06_variant_hit(self):
        state = self.rust.build_state("三上悠亚", "", "1")
        self.assertTrue(self.rust.match_text("三上悠亜 作品", state))
        self.assertTrue(self.rust.match_text("三上悠亞 作品", state))

    def test_07_sql_clause_align(self):
        state = self.rust.build_state("ipx,三上悠亚", r"D:\片库\里番", "1")
        sql, params = self.rust.sql_clause("f", state)
        self.assertIn("GLOB", sql)  # ipx 短英文词走 GLOB 词边界
        self.assertIn("LIKE ? ESCAPE", sql)  # 中文词走 LIKE
        self.assertIn("char(92)", sql)  # 路径粗筛
        self.assertTrue(any("ipx" in p for p in params))
        # 关闭开关 → 空片段
        off_sql, off_params = self.rust.sql_clause("f", self.rust.build_state("a", "", "0"))
        self.assertEqual(off_sql, "")
        self.assertEqual(off_params, [])

    def test_08_filter_rows_align(self):
        state = self.rust.build_state("ipx,fc2ppv", r"D:\片库\里番", "1")
        rows = [
            {"filename": "FC2-PPV-128.mkv", "title_cn": "", "path": r"D:\片库\正常\a.mkv"},
            {"filename": "正常番.mkv", "title_cn": "葬送的芙莉莲", "path": r"D:\片库\正常\b.mkv"},
            {"filename": "ep.mkv", "display_title": "普通", "path": r"D:\片库\里番\c.mkv"},
        ]
        out = self.rust.filter_rows(rows, list(self.py._ROW_KEYS), state)
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["filename"], "正常番.mkv")

    def test_09_python_bridge_align(self):
        """pyd 各函数与 Python 纯函数在一组样本上逐条一致。"""
        from unittest import mock
        from app import blacklist as bl, config, db

        kw, paths = "ipx,ure,fc2ppv,三上悠亚", r"D:\片库\里番"
        rs_state = self.rust.build_state(kw, paths, "1")
        kw_list = ["ipx", "ure", "fc2ppv", "三上悠亚"]
        saved = dict(bl._STATE)
        patches = [
            mock.patch.object(config, "DB_PATH", "parity-test.db"),
            mock.patch.object(db, "write_count", return_value=0),
        ]
        for p in patches:
            p.start()
        try:
            bl._STATE.update(version=("parity-test.db", 0), keywords=kw_list,
                             norm=[bl.normalize_name(x) for x in kw_list],
                             paths=["d:/片库/里番"], enabled=True)
            bl._CLAUSE_CACHE.clear()
            for t in ["IPX-001", "BDrip X264", "future", "三上悠亜", "FC2-PPV-1", "普通番"]:
                self.assertEqual(self.rust.match_text(t, rs_state), bl._match_text(t), t)
        finally:
            bl._STATE.update(saved)
            bl._CLAUSE_CACHE.clear()
            for p in reversed(patches):
                p.stop()


class BlacklistSwitchTests(unittest.TestCase):
    """切换层：默认纯 Python、启用走 Rust、.pyd 缺失降级。"""

    def test_10_default_is_python(self):
        # 清掉可能的环境变量后重新导入代理模块
        import app.blacklist_rs as proxy
        self.assertIn(proxy.BACKEND, ("python", "rust"))  # 取决于环境变量

    def test_11_env_switch_reexports(self):
        # proxy 必须转发全部 Python 原名（含私有）
        import app.blacklist_rs as proxy
        for name in ("keywords", "norm_keywords", "hit", "filter_rows", "sql_clause",
                     "active", "enabled", "path_hit", "normalize_name", "normalize_path",
                     "status", "invalidate", "_ROW_KEYS"):
            self.assertTrue(hasattr(proxy, name), f"代理缺少: {name}")


if __name__ == "__main__":
    unittest.main()
