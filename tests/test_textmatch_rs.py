"""Rust 迁移阶段 1：textmatch 可回滚切换层的回归契约。

守护三件事：
1. 默认模式（未设环境变量）→ app.textmatch 仍是纯 Python 实现，行为 100% 兼容；
2. MAGIC_RS_TEXTMATCH=1 → 切到代理，.pyd 存在时走 Rust（BACKEND=rust）；
3. .pyd 缺失/加载失败 → 自动降级到纯 Python（BACKEND=python），不崩溃。

每个用例都在独立子进程里跑（模块导入状态不可在本进程内回滚），因此不碰
真实数据库、不改业务代码、不污染其它测试的模块缓存。
"""
from __future__ import annotations

import os
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PY = ROOT / ".venv" / "Scripts" / "python.exe"
PYD = ROOT / "app" / "magic_text.pyd"


def _run(code: str, *, enable_rust: bool, stdin: str | None = None):
    env = os.environ.copy()
    env.pop("MAGIC_RS_TEXTMATCH", None)
    if enable_rust:
        env["MAGIC_RS_TEXTMATCH"] = "1"
    full = "import sys; sys.path.insert(0, " + repr(str(ROOT)) + ")\n" + code
    proc = subprocess.run(
        [str(PY), "-c", full], input=stdin, capture_output=True, text=True,
        encoding="utf-8", cwd=str(ROOT), env=env, timeout=90,
    )
    return proc.returncode, proc.stdout + proc.stderr


class TextmatchBackendSwitchTests(unittest.TestCase):
    def test_01_default_is_pure_python(self):
        code = (
            "from app import textmatch\n"
            "assert textmatch.__name__ == 'app.textmatch', textmatch.__name__\n"
            "assert not hasattr(textmatch, 'BACKEND')\n"
            "print('PY:', textmatch.normalize('Re：Zero'))\n"
        )
        rc, out = _run(code, enable_rust=False)
        self.assertEqual(rc, 0, out)
        self.assertIn("PY: rezero", out)

    @unittest.skipUnless(PYD.exists(), "magic_text.pyd 未编译（需 cargo build --features python）")
    def test_02_rust_enabled_uses_pyd(self):
        code = (
            "from app import textmatch\n"
            "assert textmatch.__name__ == 'app.textmatch_rs', textmatch.__name__\n"
            "assert textmatch.BACKEND == 'rust', textmatch.BACKEND\n"
            "print('RUST:', textmatch.normalize('Re：Zero'))\n"
        )
        rc, out = _run(code, enable_rust=True)
        self.assertEqual(rc, 0, out)
        self.assertIn("RUST: rezero", out)

    def test_03_missing_pyd_falls_back(self):
        # 真正把 .pyd 临时改名（串行执行，finally 恢复），最贴近真实缺失场景；
        # monkeypatch __import__ 对相对导入无效，不用那种方式。
        code = (
            "from app import textmatch\n"
            "assert textmatch.__name__ == 'app.textmatch_rs', textmatch.__name__\n"
            "assert textmatch.BACKEND == 'python', textmatch.BACKEND\n"
            "print('FALLBACK:', textmatch.normalize('Re：Zero'))\n"
        )
        backup = PYD.with_suffix(".pyd.bak")
        if PYD.exists():
            PYD.rename(backup)
        try:
            rc, out = _run(code, enable_rust=True)
        finally:
            if backup.exists():
                backup.rename(PYD)
        self.assertEqual(rc, 0, out)
        self.assertIn("FALLBACK: rezero", out)

    @unittest.skipUnless(PYD.exists(), "magic_text.pyd 未编译")
    def test_04_both_backends_agree(self):
        # 同一批输入，用 _run 起两个子进程分别 snap，逐字节比对输出
        payload = (
            "Re：Zero\n"
            "葬送的芙莉莲 第二季\n"
            "My DressUp Darling KKTV AAC2 0 -BlackTV\n"
            "会长是女仆大人\n"
            "电影名《分裂》主演：詹姆斯·麦卡沃伊\n"
            "\n"
        )
        code = (
            "from app import textmatch as t\n"
            "import sys\n"
            "for s in sys.stdin.read().splitlines():\n"
            "    print(repr(t.normalize(s)), repr(t.clean_title(s)),\n"
            "          t.query_variants(s, 3))\n"
        )
        rc1, py_out = _run(code, enable_rust=False, stdin=payload)
        rc2, rs_out = _run(code, enable_rust=True, stdin=payload)
        self.assertEqual(rc1, 0, py_out)
        self.assertEqual(rc2, 0, rs_out)
        self.assertEqual(py_out, rs_out, "两个后端输出不一致:\nPY:\n" + py_out + "\nRS:\n" + rs_out)


if __name__ == "__main__":
    unittest.main()
