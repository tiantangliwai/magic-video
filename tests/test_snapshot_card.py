"""「后台进程」页的 Obsidian 积累卡片契约（不写真库、不打真包）。

需求（2026-11-19）：在后台进程页加一张卡片，用户可以过一段时间自己点一次
重新积累对应数据；导出本身由 app/snapshot.py 完成，这里只验证 API 转发与前端接线。
"""
from __future__ import annotations

import unittest
from pathlib import Path
from unittest import mock

from app.api import Api
from .frontend_source import frontend_js

ROOT = Path(__file__).resolve().parent.parent
APP_JS = ROOT / "web" / "app.js"


class SnapshotApiTests(unittest.TestCase):
    """用 object.__new__ 绕过 Api.__init__，避免 init_db 写库。"""

    @staticmethod
    def _api() -> Api:
        return object.__new__(Api)

    def test_process_status_includes_snapshot_state(self):
        with mock.patch("app.api.covers.status", return_value={}), \
             mock.patch("app.api.snapshot.status", return_value={
                 "ok": True, "generated_at": "2026-11-19 23:55:11", "total": 1}), \
             mock.patch.object(Api, "_daemon_auto_start_enabled", return_value=False), \
             mock.patch.object(Api, "remote_status", return_value={"running": False}):
            with mock.patch.object(self._api(), "daemon_running", return_value={"running": False}):
                api = self._api()
                st = api.process_status()
        self.assertEqual(st["snapshot"]["generated_at"], "2026-11-19 23:55:11")
        self.assertEqual(st["snapshot"]["total"], 1)

    def test_export_snapshot_forwards_result(self):
        expected = {"ok": True, "watched": 133, "unseen": 166, "images": 295,
                    "package": "docs/封面积累_x.tar.gz"}
        with mock.patch("app.api.snapshot.export", return_value=expected) as run:
            got = self._api().export_snapshot()
        self.assertEqual(got, expected)
        run.assert_called_once_with()

    def test_export_snapshot_swallows_errors(self):
        with mock.patch("app.api.snapshot.export", side_effect=RuntimeError("boom")):
            got = self._api().export_snapshot()
        self.assertFalse(got["ok"])
        self.assertIn("boom", got["error"])

    def test_open_notes_rejects_out_of_vault_folder(self):
        vault = ROOT / "docs" / "知识积累"
        with mock.patch("app.api.snapshot.read_settings",
                        return_value=(vault, Path("Magic Video") / ".." / "..")):
            got = self._api().open_snapshot_notes()
        self.assertFalse(got["ok"])


class SnapshotCardFrontendTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.js = frontend_js()

    def test_processes_page_has_snapshot_card(self):
        self.assertIn("Obsidian 积累快照", self.js)
        for field in ("snapshot()", "snapCounts", "snap.latest", "open_snapshot_notes"):
            self.assertIn(field, self.js)
        self.assertIn("call<any>('export_snapshot')", self.js)
        self.assertIn("不是定时任务", self.js)

    def test_status_refresh_accepts_snapshot_field(self):
        self.assertIn("snapshot: s.snapshot || {}", self.js)
        for token in ("snapCounts.watched_works", "snapCounts.unseen_works", "snap.latest"):
            self.assertIn(token, self.js)

    def test_export_handler_disables_only_its_own_button(self):
        self.assertIn("const snapshot = async () =>", self.js)
        self.assertIn("call<any>('export_snapshot')", self.js)
        self.assertIn("disabled={!!c.running}", self.js)
        export_fn = self.js.split("const snapshot = async () =>", 1)[1].split("  };", 1)[0]
        self.assertIn("export_snapshot", export_fn)
        self.assertIn("setSnapResult", export_fn)
        self.assertIn("load()", export_fn)
        self.assertIn("open_snapshot_notes", self.js)


if __name__ == "__main__":
    unittest.main()
