"""Rust 迁移阶段 2：magic-core PyO3 扩展的回归契约。

守护：
1. app/magic_core.pyd 可加载且导出全部 12 个函数；
2. 关键解析结果（季/集/置信度、CSV、发布组标题、NFKC 清洗）逐条对齐 Python 实现；
3. 全角数字 int 容错（Python int("１２")==12）已对齐。

不碰真实库、不改业务代码；纯字符串/结构解析。
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_core.pyd"

REQUIRED = [
    "parse_filename", "normalize_title", "clean_line", "clean_watched_title",
    "season_tokens", "season_key", "sync_key", "work_title_from_filename",
    "episode_from_filename", "parse_line", "parse_text", "under_prefix",
]


def _load_rust():
    # 扩展导出符号是 PyInit_magic_core，加载名必须精确匹配
    spec = importlib.util.spec_from_file_location("magic_core", PYD)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@unittest.skipUnless(PYD.exists(), "magic_core.pyd 未编译（需 cargo build --features python）")
class MagicCoreTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()
        from app import importer, scanner
        cls.py_importer = importer
        cls.py_scanner = scanner

    def test_01_exports_all_functions(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_parse_filename_matches(self):
        for fn in [
            "Spy.x.Family.S01E02.1080p.WEB-DL.mkv",
            "Show.1x01.1080p.mkv",
            "Show.[01].mkv",
            "Show.01-02.mkv",
            "[DBD-Raws][100-nin no Kanojo S2][07][1080P].mkv",
        ]:
            with self.subTest(fn=fn):
                self.assertEqual(
                    self.rust.parse_filename(fn),
                    self.py_scanner.parse_filename(fn),
                )

    def test_03_text_cleaning_matches(self):
        for s in [
            "《某作品》第一季（24集）：独立日常篇，完善角色设定，建议先看。（完）",
            "零之使魔～双月的骑士～",
            "《魔法禁书目录 剧场版：恩底弥翁的奇迹》（可选）：独立故事。（完）",
        ]:
            with self.subTest(s=s):
                self.assertEqual(self.rust.clean_line(s), self.py_importer.clean_line(s))
                self.assertEqual(
                    self.rust.clean_watched_title(s),
                    self.py_importer.clean_watched_title(s),
                )

    def test_04_season_key_unicode_digit(self):
        # Python int("１２")==12，Rust 需 NFKC 对齐
        self.assertEqual(self.rust.season_key("１２"), 12)
        self.assertEqual(self.rust.season_key("abc"), 1)
        self.assertEqual(self.rust.season_key(None), 1)

    def test_05_parse_text_matches(self):
        text = "怪兽8号\nS1 （完）\nS2 - （完）\n剧场版 - 侦查任务- （完）"
        self.assertEqual(self.rust.parse_text(text), self.py_importer.parse_text(text))

    def test_06_work_title_matches(self):
        for title, ep in [
            ("[DBD-Raws][家里蹲吸血姬的苦闷][06][1080P][BDRip][HEVC-10bit][FLAC].mkv", None),
            ("[字幕组][某番名][12][1080P]", None),
            ("Kaichou wa Maid-sama! 02", 2),
        ]:
            with self.subTest(title=title):
                self.assertEqual(
                    self.rust.work_title_from_filename(title, ep),
                    self.py_importer.work_title_from_filename(title, ep),
                )


if __name__ == "__main__":
    unittest.main()
