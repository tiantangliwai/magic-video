"""iPhone PWA 远程服务层测试。

仓库首个真实本机 socket 集成测试：用 ThreadingHTTPServer 绑定 127.0.0.1:0，
urllib 显式禁用系统代理访问。所有 DB 操作走临时库（IsolatedDbTestCase），
db_guard 在测试进程全局生效，绝不会连真实库。
"""
from __future__ import annotations

import json
import socket
import threading
import urllib.error
import urllib.request
from pathlib import Path

from app import config, db
from app.remote_server import (
    ALLOWED_METHODS, READ_METHODS, WRITE_METHODS, RemoteConfig,
    access_url, call_api, create_server, format_host_for_url, is_ipv6_host,
    report_progress, resolve_video_path, sanitize_app_info,
)
from tests.base import IsolatedDbTestCase

ROOT = Path(__file__).resolve().parent.parent
TOKEN = "test-token-0123456789abcdef"


def _opener():
    return urllib.request.build_opener(urllib.request.ProxyHandler({}))


class PureLogicTests(IsolatedDbTestCase):
    """不涉及 socket 的纯逻辑：白名单、脱敏、路径安全。"""

    def setUp(self):
        super().setUp()
        self.remote = RemoteConfig(token=TOKEN, web_dir=ROOT / "web")

    # --- IPv6 绑定地址识别与 URL 格式化 ---
    def test_is_ipv6_host(self):
        for host in ("::", "::1", "2408:8207:1::5", "[::1]"):
            self.assertTrue(is_ipv6_host(host), host)
        for host in ("", "127.0.0.1", "0.0.0.0", "192.168.1.8", None):
            self.assertFalse(is_ipv6_host(host), str(host))

    def test_format_host_for_url_brackets_ipv6_only(self):
        self.assertEqual(format_host_for_url("::"), "[::]")
        self.assertEqual(format_host_for_url("::1"), "[::1]")
        self.assertEqual(format_host_for_url("[::1]"), "[::1]")  # 不重复加括号
        self.assertEqual(format_host_for_url("2408:8207::5"), "[2408:8207::5]")
        self.assertEqual(format_host_for_url("127.0.0.1"), "127.0.0.1")
        self.assertEqual(format_host_for_url("0.0.0.0"), "0.0.0.0")

    def test_access_url_formats_ipv4_and_ipv6(self):
        self.assertEqual(access_url("127.0.0.1", 8766), "http://127.0.0.1:8766/")
        self.assertEqual(access_url("::1", 8766), "http://[::1]:8766/")
        self.assertEqual(access_url("::", 8766, suffix="/index.html"),
                         "http://[::]:8766/index.html")

    # --- 认证 ---
    def test_empty_token_denies_everything(self):
        self.assertFalse(RemoteConfig(token="").authorized(""))
        self.assertFalse(RemoteConfig(token="").authorized(TOKEN))

    def test_token_matches_constant_time(self):
        self.assertTrue(self.remote.authorized(TOKEN))
        self.assertFalse(self.remote.authorized(TOKEN + "x"))
        self.assertFalse(self.remote.authorized(""))

    # --- 白名单 ---
    def test_dangerous_methods_are_not_allowed(self):
        for name in ("save_settings", "start_daemon", "stop_daemon", "play_file",
                     "open_panel", "choose_directory", "web_search", "scan_now",
                     "add_directory", "set_cover", "open_url", "delete_local_files"):
            self.assertNotIn(name, ALLOWED_METHODS, name)

    def test_read_and_write_lists_disjoint_and_cover_expected(self):
        self.assertFalse(READ_METHODS & WRITE_METHODS)
        for name in ("get_stats", "get_watched_list", "get_media_tree", "get_settings"):
            self.assertIn(name, READ_METHODS)
        for name in ("update_watched", "watchlist_move", "set_theme"):
            self.assertIn(name, WRITE_METHODS)

    def test_call_api_rejects_non_whitelisted(self):
        r = call_api(self.remote, "save_settings", [{"remote_token": "hacked"}])
        self.assertFalse(r["ok"])
        self.assertIn("未授权", r["error"])

    def test_call_api_invokes_readonly_method(self):
        r = call_api(self.remote, "get_stats", [])
        self.assertTrue(r["ok"])
        self.assertIn("files", r["result"])

    def test_library_methods_return_ok_via_bridge(self):
        # 回归：媒体库视图依赖的四个方法曾因 token 丢失在前端显示「加载失败」。
        # 这里锁定它们经 bridge 反射调用确实返回 ok，排除后端白名单/签名问题。
        for name in ("get_directories", "get_poster_wall", "get_media_tree",
                     "get_media_files_page"):
            r = call_api(self.remote, name, [{}] if name != "get_directories" else [])
            self.assertTrue(r["ok"], f"{name}: {r.get('error')}")
            self.assertIsNotNone(r["result"], name)

    def test_call_api_bad_args_returns_error_not_raise(self):
        # get_stats 不接受参数，多传一个会 TypeError，应转成 JSON 错误
        r = call_api(self.remote, "get_stats", ["extra"])
        self.assertFalse(r["ok"])

    # --- 脱敏 ---
    def test_sanitize_app_info_drops_local_paths(self):
        full = {"version": "0.1.9", "theme": "dark", "poster_columns": 0,
                "app_dir": "D:/secret", "db_path": "D:/secret/library.db",
                "potplayer": "D:/tool/PotPlayer.exe", "python": "3.13"}
        out = sanitize_app_info(full)
        self.assertEqual(out, {"version": "0.1.9", "theme": "dark", "poster_columns": 0})

    def test_get_settings_masks_remote_token(self):
        db.set_setting("remote_token", "super-secret-token")
        settings = self.remote.api.get_settings()
        self.assertEqual(settings["remote_token"], "********")
        self.assertTrue(settings["remote_token_set"])

    def test_save_settings_placeholder_keeps_existing_token(self):
        db.set_setting("remote_token", "super-secret-token")
        self.remote.api.save_settings({"remote_token": "********"})
        self.assertEqual(str(db.get_setting("remote_token")), "super-secret-token")

    def test_save_settings_rejects_bad_port(self):
        self.remote.api.save_settings({"remote_port": 99999})
        self.assertNotEqual(str(db.get_setting("remote_port", "8766")), "99999")

    # --- 路径安全 ---
    def test_resolve_video_path_rejects_bad_id(self):
        for bad in (0, -1, "abc", None):
            path, err = resolve_video_path(bad)
            self.assertIsNone(path)
            self.assertTrue(err)

    def test_resolve_video_path_requires_registered_root(self):
        # 建一个不在 directories 白名单里的视频文件，必须拒绝
        media = self.tmp / "outside.mp4"
        media.write_bytes(b"\x00\x00\x00\x18ftypmp42")
        db.execute(
            "INSERT INTO media_files(path, filename, status) VALUES (?, ?, 'ready')",
            (str(media), "outside.mp4"),
        )
        fid = db.scalar("SELECT id FROM media_files WHERE path = ?", (str(media),))
        path, err = resolve_video_path(fid)
        self.assertIsNone(path)
        self.assertIn("扫描目录", err)

    def test_resolve_video_path_accepts_registered_root(self):
        db.execute("INSERT INTO directories(path, enabled) VALUES (?, 1)", (str(self.tmp),))
        media = self.tmp / "in.mp4"
        media.write_bytes(b"\x00\x00\x00\x18ftypmp42")
        db.execute(
            "INSERT INTO media_files(path, filename, status) VALUES (?, ?, 'ready')",
            (str(media), "in.mp4"),
        )
        fid = db.scalar("SELECT id FROM media_files WHERE path = ?", (str(media),))
        path, err = resolve_video_path(fid)
        self.assertEqual(path, media.resolve())
        self.assertEqual(err, "")


class ProgressTests(IsolatedDbTestCase):
    """进度上报语义：防回退、完成清 0、会话、幂等。"""

    def setUp(self):
        super().setUp()
        db.execute(
            "INSERT INTO directories(path, enabled) VALUES (?, 1)", (str(self.tmp),)
        )
        media = self.tmp / "ep.mp4"
        media.write_bytes(b"fake")
        db.execute(
            "INSERT INTO media_files(path, filename, status) VALUES (?, ?, 'ready')",
            (str(media), "ep.mp4"),
        )
        self.fid = int(db.scalar("SELECT id FROM media_files WHERE path = ?", (str(media),)))

    def test_first_report_writes_progress_and_session(self):
        r = report_progress(self.fid, 120000, 1200000, False)
        self.assertTrue(r["ok"])
        row = db.row("SELECT * FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertIsNotNone(row)
        self.assertEqual(int(row["position_ms"]), 120000)
        self.assertEqual(int(row["duration_ms"]), 1200000)
        self.assertEqual(int(row["completed"]), 0)
        n = db.scalar("SELECT COUNT(*) FROM watch_sessions WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(n), 1)

    def test_progress_never_goes_backwards(self):
        report_progress(self.fid, 300000, 1200000, False)
        report_progress(self.fid, 100000, 1200000, False)  # 拖回片头
        row = db.row("SELECT position_ms FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(row["position_ms"]), 300000)

    def test_completed_clears_resume_position(self):
        report_progress(self.fid, 600000, 1200000, True)
        row = db.row("SELECT position_ms, completed FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(row["position_ms"]), 0)
        self.assertEqual(int(row["completed"]), 1)
        sess = db.row("SELECT ended_at FROM watch_sessions WHERE file_id = ?", (self.fid,))
        self.assertIsNotNone(sess["ended_at"])

    def test_short_intro_does_not_create_resume(self):
        report_progress(self.fid, 5000, 1200000, False)  # 5s < ignore_seconds_at_start 30
        row = db.row("SELECT position_ms FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(row["position_ms"]), 0)

    def test_missing_duration_still_saves_resume(self):
        # 回归：转码流 v.duration 是 Infinity/NaN 时前端只能报 position、duration_ms=0。
        # 服务端不能因无时长就丢掉断点，否则「看了一半」在继续观看里查不到。
        report_progress(self.fid, 600000, 0, False)  # 10 分钟，时长 0
        row = db.row("SELECT position_ms, percent FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(row["position_ms"]), 600000)
        self.assertEqual(float(row["percent"]), 0.0)

    def test_missing_duration_beyond_intro_still_counts(self):
        # 40 秒 > 片头保护 30 秒，即使无时长也记断点（20 秒仍在保护期内会记 0）
        report_progress(self.fid, 40000, 0, False)
        row = db.row("SELECT position_ms FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(row["position_ms"]), 40000)

    def test_repeated_report_updates_same_session(self):
        report_progress(self.fid, 100000, 1200000, False)
        report_progress(self.fid, 200000, 1200000, False)
        n = db.scalar("SELECT COUNT(*) FROM watch_sessions WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(n), 1)

    def test_invalid_file_id_rejected(self):
        self.assertFalse(report_progress("abc", 100, 1000, False)["ok"])


class HttpIntegrationTests(IsolatedDbTestCase):
    """真实 HTTP 往返：认证、bridge、Range 视频、静态资源。"""

    def setUp(self):
        super().setUp()
        db.execute("INSERT INTO directories(path, enabled) VALUES (?, 1)", (str(self.tmp),))
        media = self.tmp / "ep.mp4"
        self.payload = b"\x00\x00\x00\x18ftypmp42" + b"x" * 4096
        media.write_bytes(self.payload)
        db.execute(
            "INSERT INTO media_files(path, filename, status) VALUES (?, ?, 'ready')",
            (str(media), "ep.mp4"),
        )
        self.fid = int(db.scalar("SELECT id FROM media_files WHERE path = ?", (str(media),)))

        self.server = create_server("127.0.0.1", 0, token=TOKEN, web_dir=ROOT / "web")
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.opener = _opener()

    def tearDown(self):
        # 必须在 super().tearDown()（还原 config / 清临时目录）之前停服务线程
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=3)
        self.assertFalse(self.thread.is_alive(), "服务线程未退出")
        super().tearDown()

    def _url(self, path):
        return f"http://127.0.0.1:{self.port}{path}"

    def _post(self, path, payload, token=TOKEN):
        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(
            self._url(path), data=data,
            headers={"Content-Type": "application/json", "X-Magic-Token": token},
        )
        return self.opener.open(req, timeout=5)

    def test_static_index_has_pwa_marker(self):
        with self.opener.open(self._url("/"), timeout=5) as r:
            html = r.read().decode("utf-8")
        self.assertIn('name="magic-pwa"', html)
        self.assertIn("pwa.js", html)
        self.assertIn("app.js?v=", html)

    def test_static_player_page_public(self):
        with self.opener.open(self._url("/player.html"), timeout=5) as r:
            self.assertEqual(r.status, 200)
            self.assertIn("<video", r.read().decode("utf-8"))

    def test_bridge_requires_token(self):
        req = urllib.request.Request(
            self._url("/api/bridge"), data=b'{"name":"get_stats","args":[]}',
            headers={"Content-Type": "application/json", "X-Magic-Token": "wrong"},
        )
        with self.assertRaises(urllib.error.HTTPError) as cm:
            self.opener.open(req, timeout=5)
        self.assertEqual(cm.exception.code, 401)

    def test_bridge_returns_real_data(self):
        with self._post("/api/bridge", {"name": "get_stats", "args": []}) as r:
            body = json.loads(r.read().decode("utf-8"))
        self.assertTrue(body["ok"])
        self.assertIn("files", body["result"])

    def test_bridge_rejects_dangerous_method(self):
        with self._post("/api/bridge", {"name": "start_daemon", "args": []}) as r:
            body = json.loads(r.read().decode("utf-8"))
        self.assertFalse(body["ok"])

    def test_bridge_sanitizes_app_info(self):
        with self._post("/api/bridge", {"name": "get_app_info", "args": []}) as r:
            body = json.loads(r.read().decode("utf-8"))
        result = body["result"]
        self.assertIn("version", result)
        self.assertNotIn("db_path", result)
        self.assertNotIn("app_dir", result)
        self.assertNotIn("potplayer", result)

    def test_report_progress_via_http(self):
        with self._post("/api/report_progress", {
                "file_id": self.fid, "position_ms": 100000,
                "duration_ms": 1200000, "completed": False}) as r:
            body = json.loads(r.read().decode("utf-8"))
        self.assertTrue(body["ok"])
        row = db.row("SELECT position_ms FROM watch_progress WHERE file_id = ?", (self.fid,))
        self.assertEqual(int(row["position_ms"]), 100000)

    def test_video_full_get(self):
        with self.opener.open(self._url(f"/video/{self.fid}?token={TOKEN}"), timeout=5) as r:
            self.assertEqual(r.status, 200)
            self.assertEqual(r.headers.get("Accept-Ranges"), "bytes")
            self.assertEqual(r.read(), self.payload)

    def test_video_range_returns_206(self):
        req = urllib.request.Request(
            self._url(f"/video/{self.fid}?token={TOKEN}"),
            headers={"Range": "bytes=4-11"},
        )
        with self.opener.open(req, timeout=5) as r:
            self.assertEqual(r.status, 206)
            self.assertEqual(r.headers.get("Content-Range"),
                             f"bytes 4-11/{len(self.payload)}")
            self.assertEqual(r.read(), self.payload[4:12])

    def test_video_requires_token(self):
        with self.assertRaises(urllib.error.HTTPError) as cm:
            self.opener.open(self._url(f"/video/{self.fid}"), timeout=5)
        self.assertEqual(cm.exception.code, 401)

    def test_video_rejects_unknown_id(self):
        with self.assertRaises(urllib.error.HTTPError) as cm:
            self.opener.open(self._url(f"/video/999999?token={TOKEN}"), timeout=5)
        self.assertEqual(cm.exception.code, 404)

    def test_subtitle_list_requires_token(self):
        with self.assertRaises(urllib.error.HTTPError) as cm:
            self.opener.open(self._url(f"/api/subtitles?id={self.fid}"), timeout=5)
        self.assertEqual(cm.exception.code, 401)

    def test_subtitle_list_and_vtt(self):
        # 一个同名 SRT：应被扫描到，且 VTT 接口返回 text/vtt（用 fake ffmpeg 生成）
        sub = self.tmp / "ep.srt"
        sub.write_text("1\n00:00:00,000 --> 00:00:01,000\nhello\n", encoding="utf-8")
        from unittest import mock
        def fake_to_webvtt(src, dst, ffmpeg=None):
            Path(dst).write_text("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nhello\n", encoding="utf-8")
            return True, ""
        with mock.patch("app.subtitles.to_webvtt", side_effect=fake_to_webvtt):
            with self.opener.open(self._url(f"/api/subtitles?id={self.fid}&token={TOKEN}"), timeout=5) as r:
                body = json.loads(r.read().decode("utf-8"))
            self.assertTrue(body["ok"])
            self.assertEqual(len(body["result"]["subtitles"]), 1)
            idx = body["result"]["subtitles"][0]["index"]
            with self.opener.open(self._url(f"/api/subtitle/{self.fid}/{idx}?token={TOKEN}"), timeout=5) as r:
                self.assertTrue(r.headers.get("Content-Type", "").startswith("text/vtt"))
                self.assertIn("WEBVTT", r.read().decode("utf-8"))

    def test_subtitle_vtt_rejects_bad_index(self):
        with self.assertRaises(urllib.error.HTTPError) as cm:
            self.opener.open(self._url(f"/api/subtitle/{self.fid}/999?token={TOKEN}"), timeout=5)
        self.assertEqual(cm.exception.code, 404)

    def test_video_unbounded_range_is_capped(self):
        req = urllib.request.Request(
            self._url(f"/video/{self.fid}?token={TOKEN}"),
            headers={"Range": "bytes=0-"},
        )
        with self.opener.open(req, timeout=5) as r:
            cr = r.headers.get("Content-Range", "")
            self.assertEqual(r.status, 206)
            # 文件很小，封顶值大于文件时应仍返回整文件
            self.assertIn(f"/{len(self.payload)}", cr)

    def test_cover_rejects_path_traversal(self):
        with self.assertRaises(urllib.error.HTTPError) as cm:
            self.opener.open(self._url("/cover/../../secret.jpg"), timeout=5)
        self.assertEqual(cm.exception.code, 404)


class Ipv6BindingTests(IsolatedDbTestCase):
    """IPv6 绑定：::1 纯 IPv6、:: 双栈。跳过本机无 IPv6 的环境。"""

    def _ipv6_available(self):
        sock = socket.socket(socket.AF_INET6, socket.SOCK_STREAM)
        try:
            sock.bind(("::1", 0))
            return True
        except OSError:
            return False
        finally:
            sock.close()

    def setUp(self):
        super().setUp()
        if not self._ipv6_available():
            self.skipTest("本机不支持 IPv6")
        self.opener = _opener()

    def _start(self, host):
        server = create_server(host, 0, token=TOKEN, web_dir=ROOT / "web")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(self._stop, server, thread)
        return server, server.server_address[1]

    @staticmethod
    def _stop(server, thread):
        server.shutdown()
        server.server_close()
        thread.join(timeout=3)

    def test_bind_ipv6_loopback_and_serve(self):
        server, port = self._start("::1")
        self.assertEqual(server.address_family, socket.AF_INET6)
        resp = self.opener.open(f"http://[::1]:{port}/manifest.webmanifest", timeout=5)
        self.assertEqual(resp.status, 200)
        self.assertTrue(resp.read())

    def test_bind_wildcard_v6_is_dual_stack(self):
        server, port = self._start("::")
        self.assertEqual(server.address_family, socket.AF_INET6)
        # :: 双栈：IPv4 与 IPv6 都应能取到静态资源
        for url_host in ("127.0.0.1", "[::1]"):
            resp = self.opener.open(
                f"http://{url_host}:{port}/manifest.webmanifest", timeout=5)
            self.assertEqual(resp.status, 200, url_host)


class FrontendPwaTests(IsolatedDbTestCase):
    """前端 shim 的关键行为用静态断言锁定（浏览器逻辑无法在 unittest 直接跑）。"""

    def test_pwa_js_persists_token_in_local_storage(self):
        src = (ROOT / "web" / "pwa.js").read_text(encoding="utf-8")
        # iOS 主屏冷启动会丢 URL token，必须落 localStorage 才能跨启动保留
        self.assertIn("localStorage.setItem(TOKEN_KEY", src)
        self.assertIn("localStorage.getItem(TOKEN_KEY)", src)
        self.assertIn("sessionStorage.getItem(TOKEN_KEY)", src)

    def test_pwa_js_rejects_on_missing_token_not_resolve_error_object(self):
        src = (ROOT / "web" / "pwa.js").read_text(encoding="utf-8")
        # 回归：曾静默 resolve({ok:false}) 被 app.js 当数据读 → 首页统计全 0
        self.assertIn("Promise.reject(new Error('缺少访问口令", src)
        self.assertIn("function showTokenGate", src)

    def test_pwa_js_strips_token_from_url(self):
        src = (ROOT / "web" / "pwa.js").read_text(encoding="utf-8")
        self.assertIn("history.replaceState", src)

    def test_player_reads_token_from_local_storage(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        self.assertIn("localStorage.getItem('mv_token')", src)

    def test_pwa_css_portrait_fixes(self):
        src = (ROOT / "web" / "pwa.css").read_text(encoding="utf-8")
        self.assertIn("flex-direction: row", src)  # #mainNav 横向 tab
        self.assertIn("safe-area-inset-top", src)  # 灵动岛/状态栏
        self.assertIn("repeat(2, minmax(0, 1fr))", src)  # 统计改 2 列

    def test_player_has_landscape_fullscreen_rule(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        self.assertIn("orientation: landscape", src)

    def test_remote_server_uses_http_11_and_caps_range(self):
        src = (ROOT / "app" / "remote_server.py").read_text(encoding="utf-8")
        # 回归：HTTP/1.0 + 无上界 Range 会让 Safari 暂停后卡在写 socket
        self.assertIn('protocol_version = "HTTP/1.1"', src)
        self.assertIn("MAX_RANGE_BYTES", src)
        self.assertIn("end = min(end, start + MAX_RANGE_BYTES - 1)", src)

    def test_remote_server_selects_ipv6_family_and_dual_stack(self):
        src = (ROOT / "app" / "remote_server.py").read_text(encoding="utf-8")
        self.assertIn("import socket", src)
        self.assertIn("self.address_family = socket.AF_INET6 if is_ipv6_host", src)
        self.assertIn("socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0", src)

    def test_app_js_brackets_ipv6_in_access_url(self):
        src = (ROOT / "web" / "app.js").read_text(encoding="utf-8")
        # IPv6 地址含冒号，URL 里必须加方括号，否则被当端口分隔符
        self.assertIn("String(host).includes(':')", src)
        self.assertIn("r.bind === '::'", src)
        self.assertIn("host = '::1'", src)

    def test_api_remote_status_probes_ipv6(self):
        src = (ROOT / "app" / "api.py").read_text(encoding="utf-8")
        self.assertIn('probe_host = "::1" if bind == "::" else bind.strip("[]")', src)

    def test_player_has_stall_recovery_and_subtitle_picker(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        self.assertIn("stalled", src)
        self.assertIn("function recover", src)
        self.assertIn("/api/subtitles?id=", src)
        self.assertIn("/api/subtitle/", src)
        self.assertIn("showSubtitle", src)
        self.assertIn("cache-video", src)

    def test_sw_caches_video_chunks_and_subtitles(self):
        src = (ROOT / "web" / "sw.js").read_text(encoding="utf-8")
        self.assertIn("'cache-video'", src)
        self.assertIn("CHUNK = 2 * 1024 * 1024", src)
        self.assertIn("navigator.storage.estimate", src)
        self.assertIn("Content-Range", src)

    def test_pwa_registers_service_worker(self):
        src = (ROOT / "web" / "pwa.js").read_text(encoding="utf-8")
        self.assertIn("navigator.serviceWorker.register('/sw.js')", src)

    def test_player_probes_video_info_and_handles_transcode(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        # 必须先用 /api/video_info 探测能否直传，不能盲目塞 /video/<id>
        self.assertIn("/api/video_info?id=", src)
        self.assertIn("j.direct", src)
        # 需转码时要 POST 触发 + 轮询状态
        self.assertIn("/api/transcode", src)
        self.assertIn("st.state === 'ready'", src)
        self.assertIn("setTimeout", src)

    def test_player_shows_precise_error_codes(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        # 回归：原来所有错误都显示同一句模糊提示，掩盖真实状态码
        self.assertIn("v.error.code", src)
        self.assertIn("r.status === 401", src)
        self.assertIn("解码失败", src)

    def test_player_reports_progress_on_timeupdate_not_interval(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        # 回归：setInterval 在 iOS 后台被节流 → 进度只报开头一两点就停，
        # 「看了一半」在继续观看里查不到。改用 video 原生 timeupdate 事件驱动。
        self.assertIn("addEventListener('timeupdate'", src)
        self.assertNotIn("setInterval(function () { report(false); }", src)

    def test_player_falls_back_duration_and_forces_completed_on_ended(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        # 转码流 duration 是 Infinity/NaN：用服务端 duration_ms 兜底，且无时长也照报 position
        self.assertIn("durationMsFallback", src)
        self.assertIn("function currentDurationMs", src)
        # 无时长 / Infinity 时不能因 95% 比例算不出 completed，ended 事件显式强制完成
        self.assertIn("function report(force, ended)", src)
        self.assertIn("!!(ended ||", src)
        self.assertIn("report(true, true)", src)

    def test_player_uses_sendbeacon_for_progress(self):
        src = (ROOT / "web" / "player.html").read_text(encoding="utf-8")
        # 切后台/关页时 fetch 会被取消，sendBeacon 保证进度落库
        self.assertIn("navigator.sendBeacon", src)
        self.assertIn("new Blob([payload]", src)
