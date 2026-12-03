"""标准测试库隔离守护：所有需要真实数据形态的检查都读 data/_test，不碰正库。

约定（见 AGENTS.md / docs/TESTING.md）：
- Python 单测用每位用例独立临时库（IsolatedDbTestCase）+ db_guard 硬拦正库；
- UI 检查 / API parity / 手动诊断用固定测试库 data/_test/library.db；
- scripts/sync_test_db.py 以 mode=ro 从正库做 backup，只写测试库。
"""
from __future__ import annotations

import sqlite3
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TEST_DB = ROOT / "data" / "_test" / "library.db"
SYNC = ROOT / "scripts" / "sync_test_db.py"
TASKS = ROOT / "scripts" / "tasks.mjs"


class TestDatabaseContract(unittest.TestCase):
    def test_sync_script_opens_real_db_readonly(self):
        text = SYNC.read_text(encoding="utf-8")
        self.assertIn("mode=ro", text, "必须以只读方式打开正库")
        self.assertIn("src.backup(dst)", text, "必须用 sqlite backup API 做一致性快照")
        self.assertNotIn(
            'sqlite3.connect(str(source))', text,
            "禁止以可写方式直连正库",
        )

    def test_sync_target_is_isolated_test_dir(self):
        text = SYNC.read_text(encoding="utf-8")
        self.assertIn('"data" / "_test"', text)
        self.assertIn('TEST_DB = TEST_DIR / "library.db"', text)

    def test_test_db_exists_when_synced(self):
        # 测试库是 gitignore 的生成物；同步后才存在。若存在则必须是有效 SQLite。
        if not TEST_DB.is_file():
            self.skipTest("测试库未同步（bun run test:db 生成）")
        con = sqlite3.connect(f"file:{TEST_DB.as_posix()}?mode=ro", uri=True)
        try:
            have = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'")}
            for table in ("watched_list", "media_files", "watchlist", "settings"):
                self.assertIn(table, have, f"测试库缺表 {table}")
        finally:
            con.close()

    def test_bun_registers_test_db_commands(self):
        text = TASKS.read_text(encoding="utf-8")
        self.assertIn('"test:db": testData', text)
        self.assertIn('"test:app": testApp', text)
        self.assertIn('data", "_test', text, "UI 检查必须指向测试库目录")
        # 测试库命令绝不能把 OK 指向正库
        self.assertNotIn('MAGIC_VIDEO_DATA_DIR: REAL_DATA', text.split("async function testApp")[1].split("async function")[0])

    def test_ui_check_scripts_live_in_isolated_dir(self):
        # UI 检查脚本必须放在 data/_* 隔离区（靠 __file__ 定位数据目录），
        # 绝不能放在项目根 / app / scripts 等可能默认连正库的位置。
        checkers = list((ROOT / "data" / "_uicheck").glob("ui_*.py")) + \
                   list((ROOT / "data" / "_test").glob("ui_*.py"))
        if not checkers:
            self.skipTest("UI 检查脚本未安装")
        for checker in checkers:
            with self.subTest(script=checker.name):
                parts = checker.resolve().relative_to(ROOT / "data").parts
                self.assertTrue(parts[0].startswith("_"), "检查脚本必须在 data/_* 隔离区")

    def test_ui_check_helper_never_hardcodes_real_data_dir(self):
        helper = ROOT / "data" / "_uicheck" / "ui_nomouse.py"
        if not helper.is_file():
            self.skipTest("UI 检查脚本未安装")
        text = helper.read_text(encoding="utf-8")
        self.assertNotIn("D:/magicvideo", text)
        self.assertNotIn("D:\\\\magicvideo", text)


if __name__ == "__main__":
    unittest.main()
