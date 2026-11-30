"""Rust 迁移阶段 3：library_tree / magic-tree 的回归契约。

守护：
1. 默认模式仍走纯 Python library_tree，包属性名不变；
2. MAGIC_RS_TREE=1 且 magic_tree.pyd 存在 → 代理 BACKEND=rust；
3. .pyd 缺失/加载失败 → 自动降级 BACKEND=python；
4. Rust 后端与 Python golden 在作品树/目录树上输出一致。

纯内存样本，不碰真实库。
"""
from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PY = ROOT / ".venv" / "Scripts" / "python.exe"
PYD = ROOT / "app" / "magic_tree.pyd"

ROWS = [
    {
        "id": 1, "dir_id": 1, "path": "D:/Anime/Frieren/Frieren - 01.mkv",
        "filename": "Frieren - 01.mkv", "size": 1000, "title_raw": "Frieren - 01.mkv",
        "title_guess": "Frieren", "title_cn": "葬送的芙莉莲", "match_by": "none",
        "season_no": 1, "episode_no": 1, "year": None, "status": "new",
        "deleted_at": None, "display_title": None, "position_ms": 0, "percent": 0,
        "completed": 0, "last_played_at": None,
    },
    {
        "id": 2, "dir_id": 1, "path": "D:/Anime/Frieren/Frieren - 02.mkv",
        "filename": "Frieren - 02.mkv", "size": 2000, "title_raw": "Frieren - 02.mkv",
        "title_guess": "Frieren", "title_cn": "葬送的芙莉莲", "match_by": "none",
        "season_no": 1, "episode_no": 2, "year": None, "status": "new",
        "deleted_at": None, "display_title": None, "position_ms": 0, "percent": 0,
        "completed": 0, "last_played_at": None,
    },
    {
        "id": 3, "dir_id": 1, "path": "D:/Anime/Frieren/Frieren - 02 WEB.mkv",
        "filename": "Frieren - 02 WEB.mkv", "size": 9999, "title_raw": "Frieren - 02 WEB.mkv",
        "title_guess": "Frieren", "title_cn": "葬送的芙莉莲", "match_by": "none",
        "season_no": 1, "episode_no": 2, "year": None, "status": "new",
        "deleted_at": None, "display_title": None, "position_ms": 0, "percent": 0,
        "completed": 0, "last_played_at": None,
    },
]
DIRS = [{"path": "D:/Anime", "id": 1}]


def _run(code: str):
    env = os.environ.copy()
    env.pop("MAGIC_RS_TREE", None)
    full = "import sys; sys.path.insert(0, " + repr(str(ROOT)) + ")\n" + code
    proc = subprocess.run(
        [str(PY), "-c", full], capture_output=True, text=True,
        encoding="utf-8", cwd=str(ROOT), env=env, timeout=90,
    )
    return proc.returncode, proc.stdout + proc.stderr


def _run_tree(code: str, *, enable_rust: bool):
    env = os.environ.copy()
    env.pop("MAGIC_RS_TREE", None)
    if enable_rust:
        env["MAGIC_RS_TREE"] = "1"
    prelude = (
        "import sys, json; sys.path.insert(0, " + repr(str(ROOT)) + ")\n"
        "ROWS = " + repr(ROWS) + "\n"
        "DIRS = " + repr(DIRS) + "\n"
    )
    proc = subprocess.run(
        [str(PY), "-c", prelude + code], capture_output=True, text=True,
        encoding="utf-8", cwd=str(ROOT), env=env, timeout=90,
    )
    return proc.returncode, proc.stdout + proc.stderr


class MagicTreeBackendSwitchTests(unittest.TestCase):
    def test_01_default_is_pure_python(self):
        rc, out = _run(
            "from app import library_tree\n"
            "assert library_tree.__name__ == 'app.library_tree', library_tree.__name__\n"
            "assert not hasattr(library_tree, 'BACKEND')\n"
            "print('PY_OK')\n"
        )
        self.assertEqual(rc, 0, out)
        self.assertIn("PY_OK", out)

    @unittest.skipUnless(PYD.exists(), "magic_tree.pyd 未编译（需 cargo build --features python）")
    def test_02_rust_enabled_uses_pyd(self):
        rc, out = _run_tree(
            "from app import library_tree as t\n"
            "assert t.__name__ == 'app.library_tree_rs', t.__name__\n"
            "assert t.BACKEND == 'rust', t.BACKEND\n"
            "result = t.build_tree(ROWS, 'series', DIRS, {})\n"
            "print(json.dumps(result, ensure_ascii=False, sort_keys=True))\n",
            enable_rust=True,
        )
        self.assertEqual(rc, 0, out)
        self.assertIn('"mode": "series"', out)

    def test_03_missing_pyd_falls_back(self):
        code = (
            "from app import library_tree as t\n"
            "assert t.__name__ == 'app.library_tree_rs', t.__name__\n"
            "assert t.BACKEND == 'python', t.BACKEND\n"
            "assert t.RUST_BUILD_TREE is None\n"
            "print('FALLBACK_OK')\n"
        )
        backup = PYD.with_suffix(".pyd.bak")
        if PYD.exists():
            PYD.rename(backup)
        try:
            rc, out = _run_tree(code, enable_rust=True)
        finally:
            if backup.exists():
                backup.rename(PYD)
        self.assertEqual(rc, 0, out)
        self.assertIn("FALLBACK_OK", out)

    @unittest.skipUnless(PYD.exists(), "magic_tree.pyd 未编译")
    def test_04_both_backends_agree(self):
        code = (
            "from app import library_tree as t\n"
            "for mode in ('series', 'folder'):\n"
            "    result = t.build_tree(ROWS, mode, DIRS, {})\n"
            "    print(mode, json.dumps(result, ensure_ascii=False, sort_keys=True, default=str))\n"
        )
        rc1, py_out = _run_tree(code, enable_rust=False)
        rc2, rs_out = _run_tree(code, enable_rust=True)
        self.assertEqual(rc1, 0, py_out)
        self.assertEqual(rc2, 0, rs_out)
        self.assertEqual(py_out, rs_out, "两个后端输出不一致:\nPY:\n" + py_out + "\nRS:\n" + rs_out)


@unittest.skipUnless(PYD.exists(), "magic_tree.pyd 未编译")
class MagicTreeExtensionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("magic_tree", PYD)
        cls.rust = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.rust)
        from app import library_tree
        cls.python = library_tree

    def test_05_exports_build_tree(self):
        self.assertTrue(hasattr(self.rust, "build_tree"))

    def test_06_pyd_matches_python(self):
        for mode in ("series", "folder"):
            with self.subTest(mode=mode):
                py = self.python.build_tree(ROWS, mode, DIRS, None)
                rs = self.rust.build_tree(ROWS, mode, DIRS, {})
                self.assertEqual(
                    json.loads(json.dumps(py, ensure_ascii=False, sort_keys=True)),
                    json.loads(json.dumps(rs, ensure_ascii=False, sort_keys=True)),
                )


if __name__ == "__main__":
    unittest.main()
