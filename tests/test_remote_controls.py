"""iPhone PWA 远程服务「后台进程页启停」回归测试。

进程边界双保险（与 test_daemon_autostart.py 一致）：所有 psutil 枚举与
subprocess.Popen 全部 mock，绝不真的启动/杀掉本机任何进程；数据库走临时库。
"""
from __future__ import annotations

import inspect
from pathlib import Path
from unittest import mock

from app import config, db, runtime
from app.api import Api
from tests.base import IsolatedDbTestCase

ROOT = Path(__file__).resolve().parent.parent


def _proc(cmdline, pid=4242):
    p = mock.Mock()
    p.info = {"cmdline": cmdline}
    p.pid = pid
    return p


class RemoteControlsApiTests(IsolatedDbTestCase):
    def setUp(self):
        super().setUp()
        self.api = Api()
        # 双保险：默认枚举不到进程 + 真 Popen 立即报错（漏 mock 当场失败）
        self.safe_patches = [
            mock.patch("app.api.psutil.process_iter", return_value=[]),
            mock.patch("app.api.subprocess.Popen",
                       side_effect=AssertionError("单测不得启动真实进程")),
            mock.patch("app.api.socket.create_connection",
                       side_effect=AssertionError("单测不得探测真实端口")),
        ]
        for p in self.safe_patches:
            p.start()
        db.set_setting("remote_token", "test-token-abcdef")

    def tearDown(self):
        for p in reversed(self.safe_patches):
            p.stop()
        super().tearDown()

    # ---------- 进程识别 ----------
    def _alive_conn(self):
        """端口探测返回一个空的上下文管理器（不真连）。"""
        return mock.patch("app.api.socket.create_connection", return_value=mock.MagicMock())

    def test_source_mode_recognized(self):
        with mock.patch("app.api.psutil.process_iter",
                        return_value=[_proc(["pythonw.exe", "-m", "app.remote_server"])]), \
                self._alive_conn():
            self.assertTrue(self.api.remote_status()["running"])

    def test_packaged_mode_recognized(self):
        with mock.patch("app.api.psutil.process_iter",
                        return_value=[_proc(["C:/Program Files/Magic Video.exe", "--remote-server"])]), \
                self._alive_conn():
            self.assertTrue(self.api.remote_status()["running"])

    def test_daemon_and_main_window_not_mistaken(self):
        procs = [
            _proc(["pythonw.exe", "daemon.py"], pid=1),
            _proc(["pythonw.exe", "-m", "app.api"], pid=2),
            _proc(["C:/Program Files/Magic Video.exe"], pid=3),
            _proc(["C:/Program Files/Magic Video.exe", "--daemon"], pid=4),
        ]
        with mock.patch("app.api.psutil.process_iter", return_value=procs):
            self.assertFalse(self.api.remote_status()["running"])

    def test_similar_module_name_not_mistaken(self):
        with mock.patch("app.api.psutil.process_iter",
                        return_value=[_proc(["python.exe", "-m", "app.remote_server_extra"])]):
            self.assertFalse(self.api.remote_status()["running"])

    def test_psutil_failure_degrades_to_not_running(self):
        with mock.patch("app.api.psutil.process_iter", side_effect=Exception("psutil down")):
            st = self.api.remote_status()
        self.assertTrue(st["ok"])
        self.assertFalse(st["running"])

    # ---------- 状态字段 ----------
    def test_status_reports_port_bind_and_token_set_without_leaking_token(self):
        db.set_setting("remote_port", "9876")
        db.set_setting("remote_bind", "0.0.0.0")
        st = self.api.remote_status()
        self.assertEqual(st["port"], 9876)
        self.assertEqual(st["bind"], "0.0.0.0")
        self.assertTrue(st["token_set"])
        self.assertNotIn("test-token-abcdef", str(st))

    def test_status_listening_only_when_process_alive(self):
        with mock.patch("app.api.psutil.process_iter",
                        return_value=[_proc(["pythonw.exe", "-m", "app.remote_server"])]), \
                mock.patch("app.api.socket.create_connection") as conn:
            st = self.api.remote_status()
        self.assertTrue(st["listening"])
        conn.assert_called_once()
        # 没进程时不探测端口
        with mock.patch("app.api.socket.create_connection",
                        side_effect=AssertionError("无进程不应探测端口")):
            self.assertFalse(self.api.remote_status()["running"])

    # ---------- 启停 ----------
    def test_start_uses_runtime_command_and_no_token_in_cmdline(self):
        cmd = [str(runtime.executable()), "--remote-server"]
        with mock.patch.object(self.api, "remote_status",
                               return_value={"running": False, "token_set": True}), \
                mock.patch("app.api.runtime.remote_command", return_value=cmd) as rc, \
                mock.patch("app.api.subprocess.Popen") as popen:
            r = self.api.start_remote()
        self.assertTrue(r["ok"])
        self.assertEqual(popen.call_args.args[0], cmd)
        rc.assert_called_once_with()
        self.assertNotIn("test-token-abcdef", str(popen.call_args))

    def test_start_blocked_without_token(self):
        with mock.patch.object(self.api, "remote_status",
                               return_value={"running": False, "token_set": False}):
            r = self.api.start_remote()
        self.assertFalse(r["ok"])
        self.assertIn("口令", r["error"])

    def test_start_idempotent_when_already_running(self):
        with mock.patch.object(self.api, "remote_status",
                               return_value={"running": True, "pid": 4242, "token_set": True}):
            r = self.api.start_remote()
        self.assertTrue(r["ok"])
        self.assertTrue(r["already"])
        self.assertEqual(r["pid"], 4242)

    def test_stop_terminates_only_matching_processes(self):
        target = _proc(["pythonw.exe", "-m", "app.remote_server"], pid=7)
        bystander = _proc(["pythonw.exe", "daemon.py"], pid=8)
        with mock.patch("app.api.psutil.process_iter", return_value=[target, bystander]):
            r = self.api.stop_remote()
        self.assertEqual(r["stopped"], 1)
        target.terminate.assert_called_once()
        bystander.terminate.assert_not_called()

    def test_stop_kills_on_timeout(self):
        target = _proc(["pythonw.exe", "-m", "app.remote_server"])
        target.wait.side_effect = Exception("timeout")
        with mock.patch("app.api.psutil.process_iter", return_value=[target]):
            r = self.api.stop_remote()
        self.assertEqual(r["stopped"], 1)
        target.kill.assert_called_once()

    def test_stop_empty_is_noop(self):
        self.assertEqual(self.api.stop_remote(), {"ok": True, "stopped": 0})

    # ---------- process_status 只读 ----------
    def test_process_status_includes_readonly_remote(self):
        with mock.patch.object(self.api, "remote_status",
                               return_value={"ok": True, "running": False}):
            st = self.api.process_status()
        self.assertTrue(st["ok"])
        self.assertIn("remote", st)
        self.assertFalse(st["remote"]["running"])

    # ---------- 构造期不启动 ----------
    def test_constructor_never_starts_remote(self):
        source = inspect.getsource(Api.__init__)
        self.assertNotIn("start_remote", source)
        self.assertNotIn("remote_command", source)

    # ---------- 安全：启停不进 bridge 白名单 ----------
    def test_start_stop_not_in_bridge_whitelist(self):
        from app.remote_server import ALLOWED_METHODS
        for name in ("start_remote", "stop_remote", "remote_status", "start_daemon", "stop_daemon"):
            self.assertNotIn(name, ALLOWED_METHODS)


class RemoteControlsFrontendTests(IsolatedDbTestCase):
    """前端静态契约（浏览器逻辑无法在 unittest 直接跑）。"""

    @classmethod
    def setUpClass(cls):
        cls.js = (ROOT / "web" / "app.js").read_text(encoding="utf-8")
        cls.js_src = cls.js

    def test_process_page_has_remote_card(self):
        block = self.js.split("async function renderProcesses()", 1)[1].split(
            "const RENDERERS =", 1)[0]
        for token in ("iPhone 远程服务", "id=\"procRemoteState\"", "id=\"procRemoteAddr\"",
                      "proc-remote-save", "proc-remote-start", "proc-remote-stop"):
            self.assertIn(token, block)

    def test_action_dispatch_has_remote_cases(self):
        for token in ("case 'proc-remote-save'", "case 'proc-remote-start'",
                      "case 'proc-remote-stop'", "call('start_remote')", "call('stop_remote')"):
            self.assertIn(token, self.js)

    def test_status_pipeline_carries_remote(self):
        self.assertIn("remote: st.remote || {}", self.js)
        self.assertIn("function renderRemoteStatus()", self.js)

    def test_no_forbidden_start_daemon_token(self):
        # test_daemon_autostart.py:373 禁止出现 start-daemon（连字符）
        self.assertNotIn("start-daemon", self.js)

    def test_pwa_js_degrades_remote_controls(self):
        src = (ROOT / "web" / "pwa.js").read_text(encoding="utf-8")
        self.assertIn("start_remote: function ()", src)
        self.assertIn("stop_remote: function ()", src)

    def test_pwa_hides_controls_on_phone(self):
        self.assertIn("window.__MAGIC_PWA_SERVED__", self.js)


class RemoteCommandTests(IsolatedDbTestCase):
    """runtime 命令生成（打包版不能 python -m）。"""

    def test_source_command_uses_pythonw_and_module(self):
        with mock.patch("app.runtime.is_frozen", return_value=False), \
                mock.patch("app.runtime.executable", return_value=Path("C:/py/python.exe")), \
                mock.patch("app.runtime._pythonw", return_value=Path("C:/py/pythonw.exe")):
            cmd = runtime.remote_command()
        self.assertEqual(cmd, [str(Path("C:/py/pythonw.exe")), "-m", "app.remote_server"])

    def test_frozen_command_uses_self_exe_with_flag(self):
        with mock.patch("app.runtime.is_frozen", return_value=True), \
                mock.patch("app.runtime.executable", return_value=Path("C:/app/Magic Video.exe")):
            cmd = runtime.remote_command()
        self.assertEqual(cmd, [str(Path("C:/app/Magic Video.exe")), "--remote-server"])

    def test_run_py_has_remote_server_branch(self):
        src = (ROOT / "run.py").read_text(encoding="utf-8")
        self.assertIn('"--remote-server" in sys.argv', src)
        self.assertIn("serve_forever()", src)

    def test_build_collects_remote_server_module(self):
        """Rust 零 Python 化后不再有 --hidden-import（那是 PyInstaller 的收模块语法）；

        远程服务状态改由 magic-app 的 system_api.rs 路由提供，构建链是把 Rust exe
        整个 stage 进包。这里守护 remote_status 在 Rust 后端有对应实现。
        """
        src = (ROOT / "system_api.rs").read_text(encoding="utf-8") if (ROOT / "system_api.rs").exists() else \
            (ROOT / "rust" / "crates" / "magic-app" / "src" / "system_api.rs").read_text(encoding="utf-8")
        self.assertIn('"remote_status"', src)
        self.assertIn('fn remote_status(', src)
        build = (ROOT / "build_dist.py").read_text(encoding="utf-8")
        self.assertNotIn("--hidden-import", build)
