"""外置字幕扫描 / 匹配 / 设为同名 + 前端契约测试。

单测绝不碰真库：涉及 DB 的类继承 IsolatedDbTestCase；字幕匹配器虽然不碰 DB，
但统一放在该类里，避免被 db_guard 静态扫描误判。
"""
from pathlib import Path
import unittest

from tests.base import IsolatedDbTestCase
from .frontend_source import frontend_js


class SubtitleMatcherTests(IsolatedDbTestCase):
    def _video(self, name="Test Show - 01.mkv"):
        return self.tmp / name

    def test_scan_finds_same_name_as_top_candidate(self):
        from app import subtitles
        v = self._video("Test Show - 01.mkv")
        v.write_bytes(b"x")
        same = self.tmp / "Test Show - 01.ass"
        same.write_text("[Script Info]\n", encoding="utf-8")
        other = self.tmp / "Test Show - 02.srt"
        other.write_text("1\n", encoding="utf-8")
        cands = subtitles.scan(v)
        self.assertTrue(cands)
        self.assertEqual(Path(cands[0]["path"]).name, same.name)
        self.assertGreater(cands[0]["score"], 0)

    def test_scan_checks_subdirectories(self):
        from app import subtitles
        v = self._video("Test Show - 03.mkv")
        v.write_bytes(b"x")
        subdir = self.tmp / "subs"
        subdir.mkdir()
        (subdir / "Test Show - 03.srt").write_text("1\n", encoding="utf-8")
        cands = subtitles.scan(v)
        self.assertEqual(len(cands), 1)
        self.assertEqual(Path(cands[0]["path"]).parent.name, "subs")

    def test_episode_mismatch_is_penalized(self):
        from app import subtitles
        v = self._video("Test Show - 01.mkv")
        v.write_bytes(b"x")
        (self.tmp / "Test Show - 05.ass").write_text("x", encoding="utf-8")
        cands = subtitles.scan(v)
        self.assertEqual(len(cands), 1)
        self.assertLess(cands[0]["score"], 0)

    def test_non_subtitle_files_ignored(self):
        from app import subtitles
        v = self._video("Test Show - 01.mkv")
        v.write_bytes(b"x")
        (self.tmp / "Test Show - 01.txt").write_text("x", encoding="utf-8")
        (self.tmp / "Test Show - 01.mp3").write_bytes(b"x")
        self.assertEqual(subtitles.scan(v), [])

    def test_missing_video_returns_empty(self):
        from app import subtitles
        self.assertEqual(subtitles.scan(self._video("nope.mkv")), [])


class SubtitleApiTests(IsolatedDbTestCase):
    def setUp(self):
        super().setUp()
        from app import api
        self.api = api.Api()

    def _video_with_subs(self):
        v = self.tmp / "Test Show - 01.mkv"
        v.write_bytes(b"x")
        (self.tmp / "Test Show - 01.ass").write_text("[Script Info]\nold", encoding="utf-8")
        (self.tmp / "Test Show - 01.srt").write_text("1\nnew", encoding="utf-8")
        rec = self.media("Test Show - 01.mkv", title_guess="Test Show")
        return v, rec["id"]

    def test_find_subtitles_marks_same_name_active(self):
        v, fid = self._video_with_subs()
        r = self.api.find_subtitles(file_id=fid)
        self.assertTrue(r["ok"])
        self.assertTrue(any(c["active"] and c["name"].endswith(".ass") for c in r["subtitles"]))

    def test_find_subtitles_rejects_missing_file(self):
        r = self.api.find_subtitles(file_id=999999)
        self.assertFalse(r["ok"])

    def test_select_subtitle_copies_to_same_name_and_clears_others(self):
        v, fid = self._video_with_subs()
        srt = self.tmp / "Test Show - 01.srt"
        r = self.api.select_subtitle(str(srt), file_id=fid)
        self.assertTrue(r["ok"], r.get("error"))
        # 选中的 .srt 成为唯一生效的同名字幕，内容来自源
        self.assertEqual((self.tmp / "Test Show - 01.srt").read_text(encoding="utf-8"), "1\nnew")
        # 原来同名的 .ass 被改为 .off，不会与 .srt 叠加（可逆）
        self.assertFalse((self.tmp / "Test Show - 01.ass").exists())
        self.assertTrue((self.tmp / "Test Show - 01.ass.off").exists())

    def test_select_subtitle_rejects_outside_directory(self):
        v, fid = self._video_with_subs()
        outside = self.tmp.parent / "evil.ass"
        outside.write_text("x", encoding="utf-8")
        try:
            r = self.api.select_subtitle(str(outside), file_id=fid)
            self.assertFalse(r["ok"])
            self.assertEqual((self.tmp / "Test Show - 01.ass").read_text(encoding="utf-8"),
                             "[Script Info]\nold")
        finally:
            outside.unlink(missing_ok=True)

    def test_select_subtitle_rejects_non_subtitle_extension(self):
        v, fid = self._video_with_subs()
        bad = self.tmp / "Test Show - 01.exe"
        bad.write_bytes(b"x")
        r = self.api.select_subtitle(str(bad), file_id=fid)
        self.assertFalse(r["ok"])

    def test_clear_subtitle_renames_to_off(self):
        v, fid = self._video_with_subs()
        r = self.api.clear_subtitle(file_id=fid)
        self.assertTrue(r["ok"])
        self.assertFalse((self.tmp / "Test Show - 01.ass").exists())
        self.assertTrue((self.tmp / "Test Show - 01.ass.off").exists())


class SubtitleFrontendContractTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(__file__).resolve().parents[1]
        cls.js = frontend_js()
        cls.html = cls.js  # React 源码：两套字幕下拉都是 JSX

    def test_two_control_bars_have_subtitle_select(self):
        self.assertIn("className=\"input pbar-subtitle\"", self.js)
        self.assertIn("className=\"input player-subtitle\"", self.js)

    def test_js_scans_and_switches_subtitles(self):
        self.assertIn("const refreshSubtitles = useCallback", self.js)
        self.assertIn("call<any>('find_subtitles'", self.js)
        self.assertIn("const changeSubtitle = useCallback", self.js)
        self.assertIn("call('select_subtitle'", self.js)
        self.assertIn("call('clear_subtitle'", self.js)
        self.assertIn("value === '__off__'", self.js)
        self.assertIn("onChange={(e) => void onSubtitleChange(e.target.value)}", self.js)


if __name__ == "__main__":
    unittest.main()
