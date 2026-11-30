"""Rust 迁移阶段 4：db.py 底座 / magic-db 的回归契约。

守护：
1. 默认仍走纯 Python app.db；
2. MAGIC_RS_DB=1 且 magic_db.pyd 存在 → db_rs 代理 BACKEND=rust；
3. .pyd 缺失 → 静默降级 BACKEND=python；
4. 两后端在隔离临时库上的建表 / 写入 / 读回 / 设置 / write_count 输出一致。

所有子进程都把 MAGIC_VIDEO_DATA_DIR 指向临时目录，绝不碰真实库。
"""
from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PY = ROOT / ".venv" / "Scripts" / "python.exe"
PYD = ROOT / "app" / "magic_db.pyd"

REQUIRED = [
    "now", "write_count", "is_busy", "init_db", "rows", "row", "scalar",
    "execute", "executemany", "get_setting", "get_int", "set_setting",
    "all_settings", "checkpoint",
]

SAMPLE = (
    "import json\n"
    "from app import db\n"
    "print('BACKEND_NAME', db.__name__)\n"
    "if hasattr(db, 'BACKEND'):\n"
    "    print('BACKEND', db.BACKEND)\n"
    "db.init_db()\n"
    "n = db.execute('INSERT INTO directories(path) VALUES (?)', ('D:/Anime',))\n"
    "rows = db.rows('SELECT id,path,enabled FROM directories ORDER BY id')\n"
    "db.set_setting('theme', 'dark')\n"
    "theme = db.get_setting('theme')\n"
    "wc = db.write_count()\n"
    "print(json.dumps({'n': n, 'rows': rows, 'theme': theme, 'wc': wc},\n"
    "                 ensure_ascii=False, sort_keys=True))\n"
)


def _run(code: str, *, enable_rust: bool, data_dir: Path):
    env = os.environ.copy()
    env.pop("MAGIC_RS_DB", None)
    env["MAGIC_VIDEO_DATA_DIR"] = str(data_dir)
    if enable_rust:
        env["MAGIC_RS_DB"] = "1"
    full = "import sys; sys.path.insert(0, " + repr(str(ROOT)) + ")\n" + code
    proc = subprocess.run(
        [str(PY), "-c", full], capture_output=True, text=True,
        encoding="utf-8", cwd=str(ROOT), env=env, timeout=90,
    )
    return proc.returncode, proc.stdout + proc.stderr


class MagicDbBackendSwitchTests(unittest.TestCase):
    def test_01_default_is_pure_python(self):
        with tempfile.TemporaryDirectory(prefix="magic-db-test-") as tmp:
            rc, out = _run(SAMPLE, enable_rust=False, data_dir=Path(tmp))
        self.assertEqual(rc, 0, out)
        self.assertIn("BACKEND_NAME app.db", out)
        self.assertNotIn("BACKEND rust", out)

    @unittest.skipUnless(PYD.exists(), "magic_db.pyd 未编译（需 cargo build --features python）")
    def test_02_rust_enabled_uses_pyd(self):
        with tempfile.TemporaryDirectory(prefix="magic-db-test-") as tmp:
            rc, out = _run(SAMPLE, enable_rust=True, data_dir=Path(tmp))
        self.assertEqual(rc, 0, out)
        self.assertIn("BACKEND_NAME app.db_rs", out)
        self.assertIn("BACKEND rust", out)

    def test_03_missing_pyd_falls_back(self):
        backup = PYD.with_suffix(".pyd.bak")
        if PYD.exists():
            PYD.rename(backup)
        try:
            with tempfile.TemporaryDirectory(prefix="magic-db-test-") as tmp:
                rc, out = _run(SAMPLE, enable_rust=True, data_dir=Path(tmp))
        finally:
            if backup.exists():
                backup.rename(PYD)
        self.assertEqual(rc, 0, out)
        self.assertIn("BACKEND_NAME app.db_rs", out)
        self.assertIn("BACKEND python", out)

    @unittest.skipUnless(PYD.exists(), "magic_db.pyd 未编译")
    def test_04_both_backends_agree(self):
        with tempfile.TemporaryDirectory(prefix="magic-db-py-") as py_tmp, \
             tempfile.TemporaryDirectory(prefix="magic-db-rs-") as rs_tmp:
            rc1, py_out = _run(SAMPLE, enable_rust=False, data_dir=Path(py_tmp))
            rc2, rs_out = _run(SAMPLE, enable_rust=True, data_dir=Path(rs_tmp))
        self.assertEqual(rc1, 0, py_out)
        self.assertEqual(rc2, 0, rs_out)
        py_json = json.loads([line for line in py_out.splitlines() if line.startswith("{")][-1])
        rs_json = json.loads([line for line in rs_out.splitlines() if line.startswith("{")][-1])
        self.assertEqual(py_json, rs_json)


@unittest.skipUnless(PYD.exists(), "magic_db.pyd 未编译")
class MagicDbExtensionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("magic_db", PYD)
        cls.rust = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.rust)

    def test_05_exports_primitives(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_06_now_and_busy_helpers(self):
        import re
        self.assertRegex(self.rust.now(), r"^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$")
        self.assertTrue(self.rust.is_busy("database is locked"))
        self.assertFalse(self.rust.is_busy("UNIQUE constraint failed"))


if __name__ == "__main__":
    unittest.main()
