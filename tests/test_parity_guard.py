"""parity 隔离硬闸守护：防止对拍脚本再次写进用户真实数据库。

2026-12-01 事故：写方法 parity 的种子 SQL 含 DELETE FROM watched_list，
当时环境变量在 import app.config 之后才设置，DB_PATH 已固定为真实库，
导致「看过的列表」被清空。本测试守护 rust/parity/_guard.py 这道硬闸。
"""
from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PARITY = ROOT / "rust" / "parity"


class ParityGuardTests(unittest.TestCase):
    def test_guard_module_blocks_non_library_db_paths(self):
        text = (PARITY / "_guard.py").read_text(encoding="utf-8")
        self.assertIn("MAGIC_VIDEO_DATA_DIR", text)
        self.assertIn("library.db", text)
        self.assertIn("sqlite3.connect = _guarded_connect", text)
        self.assertIn("raise AssertionError", text)

    def test_api_parity_scripts_install_guard_before_app_import(self):
        for name in (
            "run_api_parity.py",
            "run_api_write_parity.py",
            "run_api_import_parity.py",
            "run_api_misc_parity.py",
            "run_api_io_parity.py",
            "run_api_everything_parity.py",
            "run_api_poster_parity.py",
            "run_api_sync_parity.py",
        ):
            with self.subTest(script=name):
                text = (PARITY / name).read_text(encoding="utf-8")
                self.assertIn("from _guard import guard", text)
                self.assertLess(
                    text.index("from _guard import guard"),
                    text.index("from app import"),
                    f"{name} 必须在 import app.* 之前安装硬闸",
                )

    def test_child_processes_also_install_guard(self):
        for name in ("run_api_write_parity.py", "run_api_import_parity.py", "run_api_misc_parity.py", "run_api_io_parity.py", "run_api_everything_parity.py", "run_api_poster_parity.py", "run_api_sync_parity.py"):
            with self.subTest(script=name):
                text = (PARITY / name).read_text(encoding="utf-8")
                self.assertIn("GUARD_CODE", text)
                self.assertIn("guard(os.environ['MAGIC_VIDEO_DATA_DIR'])", text)
                self.assertIn("code = GUARD_CODE + (", text)

    def test_no_script_hardcodes_user_data_dir_as_override(self):
        for script in PARITY.glob("run_api*.py"):
            with self.subTest(script=script.name):
                text = script.read_text(encoding="utf-8")
                self.assertNotIn(
                    'os.environ["MAGIC_VIDEO_DATA_DIR"] = "D:/magicvideo"',
                    text,
                )


if __name__ == "__main__":
    unittest.main()
