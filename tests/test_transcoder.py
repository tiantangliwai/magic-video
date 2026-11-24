"""视频转码模块单测：ffmpeg 探测、直传判定、状态机、降级、缓存清除。

严格隔离：不启动真实 ffmpeg、不碰真实库、不写真实缓存目录。
"""
from __future__ import annotations

import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from app import transcoder  # noqa: E402


class FfmpegDetectionTests(unittest.TestCase):
    def test_which_first(self):
        with mock.patch("app.transcoder.shutil.which", return_value="C:/bin/ffmpeg.exe"):
            self.assertEqual(transcoder.ffmpeg_path(), Path("C:/bin/ffmpeg.exe"))

    def test_jellyfin_fallback(self):
        with mock.patch("app.transcoder.shutil.which", return_value=None), \
                mock.patch.object(Path, "is_file", return_value=True):
            p = transcoder.ffmpeg_path()
            self.assertIsNotNone(p)
            self.assertIn("Jellyfin", str(p))

    def test_none_when_missing(self):
        # db 是 ffmpeg_path 内延迟导入的，这里直接让自定义路径分支不触发即可
        with mock.patch("app.transcoder.shutil.which", return_value=None), \
                mock.patch.object(Path, "is_file", return_value=False):
            self.assertIsNone(transcoder.ffmpeg_path())


class DirectDecisionTests(unittest.TestCase):
    def test_mp4_direct(self):
        self.assertFalse(transcoder.needs_transcode("D:/a/视频.mp4"))
        self.assertFalse(transcoder.needs_transcode("D:/a/视频.MP4"))
        self.assertFalse(transcoder.needs_transcode("D:/a/视频.m4v"))
        self.assertFalse(transcoder.needs_transcode("D:/a/视频.mov"))

    def test_mkv_and_old_formats_need_transcode(self):
        for ext in ("mkv", "avi", "rmvb", "flv", "ts", "wmv"):
            self.assertTrue(transcoder.needs_transcode(f"D:/a/视频.{ext}"), ext)


class ProgressParseTests(unittest.TestCase):
    def test_valid_line(self):
        self.assertEqual(transcoder._parse_progress("out_time=00:00:12.50"), 12)
        self.assertEqual(transcoder._parse_progress("out_time=01:02:03.99"), 3723)

    def test_ignores_other_lines(self):
        self.assertIsNone(transcoder._parse_progress("progress=continue"))
        self.assertIsNone(transcoder._parse_progress("out_time_ms=12500000"))


class StatusTests(unittest.TestCase):
    def setUp(self):
        self._jobs = dict(transcoder._jobs)
        transcoder._jobs.clear()
        self.tmp = tempfile.TemporaryDirectory()
        self.patcher = mock.patch.object(transcoder.config, "DATA_DIR", Path(self.tmp.name))
        self.patcher.start()

    def tearDown(self):
        self.patcher.stop()
        transcoder._jobs.clear()
        transcoder._jobs.update(self._jobs)
        self.tmp.cleanup()

    def test_idle_status(self):
        st = transcoder.job_status(42)
        self.assertEqual(st["state"], "idle")
        self.assertEqual(st["progress"], 0)

    def test_cache_file_reports_ready_even_without_job(self):
        target = transcoder.cache_file(42)
        target.write_bytes(b"fake mp4")
        st = transcoder.job_status(42)
        self.assertEqual(st["state"], "ready")
        self.assertEqual(st["encoder"], "cached")

    def test_clear_cache_removes_files_and_job(self):
        transcoder.cache_file(42).write_bytes(b"x")
        transcoder._jobs[42] = transcoder.TranscodeJob(file_id=42, state="ready")
        transcoder.clear_cache(42)
        self.assertFalse(transcoder.cache_file(42).exists())
        self.assertNotIn(42, transcoder._jobs)

    def test_ensure_reports_failed_when_source_missing(self):
        st = transcoder.ensure_transcoded(42, "D:/no/such/file.mkv", 1000)
        self.assertEqual(st["state"], "failed")
        self.assertIn("不存在", st["error"])

    def test_ensure_reports_failed_without_ffmpeg(self):
        with tempfile.NamedTemporaryFile(suffix=".mkv", delete=False) as fh:
            fh.write(b"x")
            src = fh.name
        try:
            with mock.patch("app.transcoder.ffmpeg_path", return_value=None):
                st = transcoder.ensure_transcoded(42, src, 1000)
            self.assertEqual(st["state"], "failed")
            self.assertIn("ffmpeg", st["error"])
        finally:
            os.unlink(src)

    def test_ensure_starts_one_job_for_same_id(self):
        with tempfile.NamedTemporaryFile(suffix=".mkv", delete=False) as fh:
            fh.write(b"x")
            src = fh.name
        try:
            with mock.patch("app.transcoder.ffmpeg_path", return_value=Path("C:/ffmpeg.exe")), \
                    mock.patch("app.transcoder.threading.Thread") as thread_cls:
                st1 = transcoder.ensure_transcoded(42, src, 1000)
                st2 = transcoder.ensure_transcoded(42, src, 1000)
            self.assertEqual(st1["state"], "transcoding")
            self.assertEqual(st2["state"], "transcoding")
            thread_cls.assert_called_once()  # 同一 id 只起一次
        finally:
            os.unlink(src)


class CommandBuildTests(unittest.TestCase):
    def test_nvenc_command(self):
        cmd = transcoder._build_cmd(Path("ffmpeg"), Path("in.mkv"), Path("out.mp4"), "nvenc")
        self.assertIn("h264_nvenc", cmd)
        self.assertIn("yuv420p", cmd)
        self.assertIn("+faststart", cmd)
        self.assertIn("-c:a", cmd)
        self.assertIn("aac", cmd)

    def test_libx264_command(self):
        cmd = transcoder._build_cmd(Path("ffmpeg"), Path("in.mkv"), Path("out.mp4"), "libx264")
        self.assertIn("libx264", cmd)
        self.assertIn("veryfast", cmd)


class NvencHintTests(unittest.TestCase):
    def test_source_damage_not_retried(self):
        self.assertTrue(transcoder._nvenc_hint("Invalid data found when processing input"))
        self.assertTrue(transcoder._nvenc_hint("moov atom not found"))

    def test_encoder_error_should_retry(self):
        self.assertFalse(transcoder._nvenc_hint("NVENC: device could not be opened"))
        self.assertFalse(transcoder._nvenc_hint(""))


if __name__ == "__main__":
    unittest.main()
