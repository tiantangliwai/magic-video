"""Bun 命令入口契约：统一 dev / package / test 等命令，debug 模式真开 DevTools。

这里只做静态契约检查，不启动窗口、不打包、不连接真实数据库。
"""
from __future__ import annotations

import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class BunCommandTests(unittest.TestCase):
    def test_package_json_defines_all_commands(self):
        data = json.loads((ROOT / "package.json").read_text(encoding="utf-8"))
        self.assertEqual(data.get("type"), "module")
        scripts = data.get("scripts", {})
        expected = {
            "dev", "start", "daemon", "build", "build:debug", "package",
            "package:zip", "test", "test:list", "check", "selftest", "restore",
        }
        self.assertTrue(expected.issubset(scripts), f"缺少脚本：{sorted(expected - set(scripts))}")
        for name, command in scripts.items():
            entry = "scripts/restore.mjs" if name == "restore" else "scripts/tasks.mjs"
            self.assertIn(entry, command, f"{name} 未走统一入口")

    def test_tasks_script_wires_dev_and_package(self):
        text = (ROOT / "scripts" / "tasks.mjs").read_text(encoding="utf-8")
        for token in (
            "async function dev(",
            "async function packageApp(",
            '"package": packageApp,',
            "MAGIC_VIDEO_RES_DIR",
            # 纯 Rust + React：旧的 dev.py 已删，dev 用隔离空库，Rust 自己 init_db。
            "Rust 会自动 init_db",
            "build_dist.py",
            "run_changed_tests.py",
            "--debug",
            "--no-devtools",
            "bun dev",
            "bun run package",
        ):
            self.assertIn(token, text, f"tasks.mjs 缺少契约：{token}")

    def test_dev_uses_debug_build_and_isolated_db(self):
        text = (ROOT / "scripts" / "tasks.mjs").read_text(encoding="utf-8")
        self.assertIn("const EXE_DEBUG", text)
        self.assertIn('path.join(ROOT, "data", "dev")', text)
        self.assertIn(r'REAL_DATA = "D:\\magicvideo"', text)
        self.assertIn('--real', text)
        # dev 不再复制真实库，改用 data/dev 隔离空库（Rust 自动 init_db）。
        self.assertIn("Rust 会自动 init_db", text)
        self.assertNotIn("dev.py", text)

    def test_dev_launches_via_explorer_to_avoid_white_screen(self):
        # 工具链直接 spawn 的进程被注入 tsbx.dll，WebView2 初始化卡住 → 白屏（截图实证）。
        # dev 默认走 explorer ShellExecute，与用户双击行为一致；--direct 保留阻塞式。
        text = (ROOT / "scripts" / "tasks.mjs").read_text(encoding="utf-8")
        self.assertIn("explorer.exe", text)
        self.assertIn("ShellExecute", text)
        self.assertIn('flags.has("--direct")', text)
        self.assertIn('"--data-dir"', text)
        self.assertIn('"--res-dir"', text)
        main = (ROOT / "rust" / "crates" / "magic-app" / "src" / "main.rs").read_text(encoding="utf-8")
        self.assertIn('arg_after("--data-dir")', main)
        self.assertIn('arg_after("--res-dir")', main)

    def test_rust_debug_flag_enables_devtools(self):
        main = (ROOT / "rust" / "crates" / "magic-app" / "src" / "main.rs").read_text(encoding="utf-8")
        self.assertIn('a == "--debug"', main)
        self.assertIn("with_devtools(true)", main)
        self.assertIn("webview.open_devtools()", main)


if __name__ == "__main__":
    unittest.main()
