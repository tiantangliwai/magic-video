"""Rust 迁移阶段 6：magic-bridge PyO3 扩展的回归契约。

守护：
1. app/magic_bridge.pyd 可加载且导出全部函数；
2. 白名单 / 脱敏 / call_api 响应封装逐条对齐 app/remote_server.py；
3. 安全边界：set_cover / 播放 / 进程 / 网络类方法一律不在白名单；
   get_app_info / get_settings 绝不外泄本机路径与 token。

不碰真实库、不实例化 Api、不调用任何业务方法；纯契约层。
"""
from __future__ import annotations

import importlib.util
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_bridge.pyd"

REQUIRED = [
    "is_allowed", "is_read", "is_write", "all_sorted", "read_sorted", "write_sorted",
    "sanitize_app_info", "sanitize_settings", "authorize", "wrap_result",
    "wrap_type_error", "wrap_exception", "bridge_call",
]


def _load_rust():
    spec = importlib.util.spec_from_file_location("magic_bridge", PYD)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@unittest.skipUnless(PYD.exists(), "magic_bridge.pyd 未编译（需 cargo build --features python）")
class MagicBridgeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()
        from app import remote_server as rs
        cls.rs = rs

    def test_01_exports_all_functions(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_allowlist_matches_python(self):
        self.assertEqual(set(self.rust.all_sorted()), set(self.rs.ALLOWED_METHODS))
        self.assertEqual(set(self.rust.read_sorted()), set(self.rs.READ_METHODS))
        self.assertEqual(set(self.rust.write_sorted()), set(self.rs.WRITE_METHODS))
        # 只读与写集合互斥
        self.assertFalse(set(self.rs.READ_METHODS) & set(self.rs.WRITE_METHODS))

    def test_03_security_boundary(self):
        # PWA 明确不开放的高风险方法必须拒绝
        for name in ("set_cover", "play_file", "play_embedded", "player_control",
                     "delete_local_files", "start_daemon", "stop_daemon", "choose_import_file",
                     "open_url", "web_search", "obsidian_sync", "import_backup", "scan_now"):
            self.assertFalse(self.rust.is_allowed(name), f"不应放行：{name}")
        self.assertFalse(self.rust.is_allowed(""))
        self.assertFalse(self.rust.is_allowed("get_stats "))  # 精确匹配，无 trim

    def test_04_sanitize_app_info(self):
        info = {"version": "0.1.9", "theme": "dark", "poster_columns": 5,
                "db_path": "D:/magicvideo/library.db", "python": "C:/py.exe", "remote_token": "secret"}
        out = self.rust.sanitize_app_info(json.dumps(info))
        self.assertEqual(out, {"version": "0.1.9", "theme": "dark", "poster_columns": 5})
        self.assertEqual(self.rust.sanitize_app_info(json.dumps({})),
                         {"version": "", "theme": "light", "poster_columns": 0})
        self.assertEqual(self.rust.sanitize_app_info(json.dumps({"theme": "", "poster_columns": "4"}))["poster_columns"], 4)

    def test_05_sanitize_settings(self):
        settings = {"theme": "dark", "db_path": "x", "autostart_command": "cmd",
                    "app_dir": "d", "potplayer": "p", "python": "py", "remote_token": "tok", "foo": "bar"}
        out = self.rust.sanitize_settings(json.dumps(settings))
        for key in ("db_path", "autostart_command", "app_dir", "potplayer", "python", "remote_token"):
            self.assertNotIn(key, out)
        self.assertEqual(out["theme"], "dark")
        self.assertEqual(out["foo"], "bar")

    def test_06_authorize_errors(self):
        self.assertEqual(self.rust.authorize("get_stats", True), {"ok": True})
        self.assertEqual(self.rust.authorize("set_cover", True),
                         {"ok": False, "error": "方法未授权或不存在：set_cover"})
        self.assertEqual(self.rust.authorize("get_stats", False),
                         {"ok": False, "error": "方法未实现：get_stats"})

    def test_07_error_prefixes(self):
        self.assertEqual(self.rust.wrap_type_error("bad"),
                         {"ok": False, "error": "参数不匹配：bad"})
        self.assertEqual(self.rust.wrap_exception("boom"),
                         {"ok": False, "error": "调用失败：boom"})

    def test_08_bridge_call_contract(self):
        ok = self.rust.bridge_call("get_stats", True, "ok", json.dumps({"ok": True, "total": 3}))
        self.assertEqual(ok, {"ok": True, "result": {"ok": True, "total": 3}})
        # 脱敏在 bridge_call 内生效
        info = {"version": "0.1.9", "theme": "dark", "poster_columns": 5, "db_path": "secret"}
        wrapped = self.rust.bridge_call("get_app_info", True, "ok", json.dumps(info))
        self.assertNotIn("db_path", wrapped["result"])
        # 异常分类
        self.assertIn("参数不匹配", self.rust.bridge_call("get_stats", True, "type", None, "x")["error"])
        self.assertIn("调用失败", self.rust.bridge_call("get_stats", True, "exception", None, "y")["error"])
        # 拒绝未授权
        self.assertIn("未授权", self.rust.bridge_call("set_cover", True, "ok", "{}")["error"])


if __name__ == "__main__":
    unittest.main()
