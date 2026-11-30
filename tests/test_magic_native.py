"""Rust 迁移阶段 5：magic-native PyO3 扩展（纯逻辑底座）的回归契约。

守护：
1. app/magic_native.pyd 可加载且导出全部函数；
2. 关键纯函数（runtime 命令、potplayer 整形、蓝牙探测、文件安全、主题状态）
   逐条对齐 Python 实现；
3. banker's rounding、边界与优雅降级路径一致。

不碰真实库、注册表、音频设备、窗口、磁盘；全部纯函数 / 注入式入参。
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_native.pyd"

REQUIRED = [
    "main_command", "daemon_command", "remote_command", "command_line", "autostart_command",
    "py_round_int", "py_round2", "parse_media_name", "format_seek", "binding", "speed_step",
    "speed_plan", "healthy", "state_label", "status_shape", "play_args",
    "is_render_endpoint", "configured_name", "error_result", "probe",
    "is_safe_video_path", "is_safe_directory", "is_dark", "unsupported", "no_window",
    "apply_result", "all_constants",
    # 真 Win32（真机手测用；默认不接生产）
    "win32_is_windows", "win32_guard", "win32_acquire", "win32_acquire_daemon",
    "win32_activate", "win32_registry_status", "win32_registry_enable", "win32_registry_disable",
    "win32_dwm_apply", "win32_trash", "win32_find_window", "win32_window_title",
    "win32_send", "win32_find_main", "win32_embed_attach", "win32_embed_detach",
    "win32_embed_status",
]


def _load_rust():
    spec = importlib.util.spec_from_file_location("magic_native", PYD)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@unittest.skipUnless(PYD.exists(), "magic_native.pyd 未编译（需 cargo build --features python）")
class MagicNativeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()

    def test_01_exports_all_functions(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_runtime_commands(self):
        exe, pyw, root = r"D:\a\Magic Video.exe", r"D:\a\pythonw.exe", r"D:\project\magic video"
        self.assertEqual(self.rust.main_command(True, exe, pyw, root), [exe])
        self.assertEqual(self.rust.main_command(False, exe, pyw, root),
                         [pyw, str(Path(root) / "run.py")])
        self.assertEqual(self.rust.daemon_command(True, exe, pyw, root), [exe, "--daemon"])
        self.assertEqual(self.rust.remote_command(True, exe, pyw), [exe, "--remote-server"])
        self.assertEqual(self.rust.remote_command(False, exe, pyw), [pyw, "-m", "app.remote_server"])
        self.assertEqual(self.rust.command_line(["a", "b c"]), '"a" "b c"')
        self.assertIn("--daemon", self.rust.autostart_command(True, exe, pyw, root))

    def test_03_rounding_bankers(self):
        self.assertEqual(self.rust.py_round_int(0.5), 0)   # half to even
        self.assertEqual(self.rust.py_round_int(1.5), 2)
        self.assertEqual(self.rust.py_round_int(2.5), 2)
        self.assertEqual(self.rust.py_round_int(-0.5), 0)
        self.assertEqual(self.rust.py_round2(1.25), round(1.25, 2))
        self.assertEqual(self.rust.py_round2(2.675), round(2.675, 2))

    def test_04_potplayer_pure(self):
        from app import potplayer
        for title in ["Show - 01.mkv - PotPlayer", "no sep.mkv", "  A - B - PotPlayer"]:
            self.assertEqual(self.rust.parse_media_name(title), potplayer.parse_media_name(title))
        self.assertEqual(self.rust.format_seek(3661000), "01:01:01")
        self.assertEqual(self.rust.format_seek(-100), "00:00:00")
        self.assertEqual(self.rust.binding("play_pause", "space"), "SPACE")
        self.assertEqual(self.rust.binding("play_pause", "ZZZ"), "SPACE")
        self.assertEqual(self.rust.speed_step("0.5"), 0.5)
        self.assertEqual(self.rust.speed_step("0.3"), 0.25)
        plan = self.rust.speed_plan(2.0, 0.5)
        self.assertTrue(plan["ok"])
        self.assertEqual(plan["presses"], 2)
        self.assertEqual(plan["actual"], 2.0)
        self.assertFalse(self.rust.speed_plan("abc", 0.5)["ok"])
        self.assertFalse(self.rust.speed_plan(5.0, 0.5)["ok"])

    def test_05_status_shape(self):
        from app import potplayer
        s = self.rust.status_shape("Show.mkv - PotPlayer", 100000, 25000, 2, 999, True)
        self.assertTrue(s["available"])
        self.assertEqual(s["position_ms"], 25000)
        self.assertEqual(s["duration_ms"], 100000)
        self.assertEqual(s["percent"], 25.0)
        self.assertEqual(s["state"], "playing")
        self.assertEqual(s["media_name"], potplayer.parse_media_name("Show.mkv - PotPlayer"))
        zero = self.rust.status_shape("Show.mkv - PotPlayer", 0, 5, 1, 999, False)
        self.assertEqual(zero["percent"], 0.0)
        self.assertEqual(zero["position_ms"], 5)

    def test_06_bluetooth_probe(self):
        import json
        devices = [
            {"id": "{0.0.0.aaa}", "friendly": "JBL Flip", "state": "unplugged"},
            {"id": "{0.0.0.bbb}", "friendly": "JBL Flip", "state": "active"},
            {"id": "{0.0.1.ccc}", "friendly": "JBL Flip Mic", "state": "active"},
        ]
        j = json.dumps(devices, ensure_ascii=False)
        self.assertEqual(self.rust.probe("", j, "")["status"], "disabled")
        self.assertEqual(self.rust.probe("JBL", j, "{0.0.0.bbb}")["status"], "active")
        switched = self.rust.probe("JBL", j, "{0.0.0.other}")
        self.assertEqual(switched["status"], "switched")
        self.assertEqual(self.rust.probe("JBL", j, "")["status"], "switched")
        self.assertEqual(self.rust.probe("NoSuch", j, "")["status"], "not_found")
        self.assertEqual(self.rust.probe("JBL", json.dumps([devices[0]]), "")["status"], "link_down")
        self.assertTrue(self.rust.is_render_endpoint("{0.0.0.abc}"))
        self.assertFalse(self.rust.is_render_endpoint("{0.0.1.abc}"))
        self.assertEqual(self.rust.configured_name("  JBL  "), "JBL")
        self.assertEqual(self.rust.error_result("RuntimeError")["status"], "error")

    def test_07_fileops_safe(self):
        ok, reason = self.rust.is_safe_video_path(r"D:\Anime\a.mkv")
        self.assertTrue(ok, reason)
        ok, reason = self.rust.is_safe_video_path("relative.mkv")
        self.assertFalse(ok)
        ok, reason = self.rust.is_safe_video_path(r"C:\Windows\a.mkv")
        self.assertFalse(ok)
        ok, reason = self.rust.is_safe_directory(r"D:\Anime\S01", [r"D:\Anime"], True)
        self.assertTrue(ok, reason)
        ok, reason = self.rust.is_safe_directory(r"E:\Other", [r"D:\Anime"], True)
        self.assertFalse(ok)
        ok, reason = self.rust.is_safe_directory(r"D:\Anime", [], False)
        self.assertFalse(ok)

    def test_08_theme_state(self):
        self.assertTrue(self.rust.is_dark("dark"))
        self.assertTrue(self.rust.is_dark(" DARK "))
        self.assertFalse(self.rust.is_dark("light"))
        self.assertFalse(self.rust.is_dark(None))
        self.assertFalse(self.rust.unsupported()["ok"])
        self.assertFalse(self.rust.no_window()["ok"])
        good = self.rust.apply_result(True, True, 123)
        self.assertTrue(good["ok"])
        self.assertEqual(good["hwnd"], 123)
        bad = self.rust.apply_result(False, True, 0)
        self.assertFalse(bad["ok"])
        self.assertIn("DWM", bad["error"])

    def test_09_constants_align(self):
        from app import single_instance, potplayer, theme_native
        c = self.rust.all_constants()
        self.assertEqual(c["MUTEX_NAME"], single_instance.MUTEX_NAME)
        self.assertEqual(c["WINDOW_TITLE"], single_instance.WINDOW_TITLE)
        self.assertEqual(c["POT_GET_TOTAL_TIME"], potplayer.POT_GET_TOTAL_TIME)
        self.assertEqual(c["POT_SEND_VIRTUAL_KEY"], potplayer.POT_SEND_VIRTUAL_KEY)
        self.assertEqual(c["DWMWA_COLOR_DEFAULT"], theme_native.DWMWA_COLOR_DEFAULT)

    def test_10_win32_readonly_smoke(self):
        """真 Win32 封装的只读安全冒烟：只调不改系统状态的函数。

        会改状态的 enable/disable/dwm_apply/trash/embed_attach 只在真机手测清单里，
        单测绝不触发（避免写注册表 / 切标题栏 / 删文件 / 改窗口父子关系）。
        """
        import sys
        self.assertTrue(self.rust.win32_is_windows(), "当前应是 Windows 构建")
        # 只读 / 进程内语义，可安全调用
        self.assertIsInstance(self.rust.win32_acquire(), bool)
        self.assertIsInstance(self.rust.win32_acquire_daemon(), bool)
        self.assertIsInstance(self.rust.win32_find_main(True), int)
        self.assertIsInstance(self.rust.win32_find_window(0), int)
        status = self.rust.win32_embed_status()
        self.assertIn("attached", status)
        # 不存在句柄上读标题/发消息必须安全降级
        self.assertEqual(self.rust.win32_window_title(0), "")
        self.assertEqual(self.rust.win32_send(0, 0x5002, 0), 0)


if __name__ == "__main__":
    unittest.main()
