"""发布组文件名 → 作品名提取（看过的列表去重的核心纯函数）。"""
from __future__ import annotations

import unittest

from app import importer

W = importer.work_title_from_filename
E = importer.episode_from_filename


class EpisodeFromFilenameTests(unittest.TestCase):
    def test_bracket_number_used_when_field_null(self):
        name = "[DBD-Raws][家里蹲吸血姬的苦闷][06][1080P][BDRip][HEVC-10bit][FLAC].mkv"
        self.assertEqual(E(name, None), 6)

    def test_field_takes_priority(self):
        self.assertEqual(E("[DBD-Raws][片名][01][1080P].mkv", 3), 3)

    def test_range_bracket_not_parsed(self):
        self.assertIsNone(E("[DBD-Raws][片名][01-12TV全集][1080P].mkv", None))

    def test_no_number_returns_none(self):
        self.assertIsNone(E("Show Movie.mkv", None))


class ReleaseTitleTests(unittest.TestCase):
    def test_dbd_rawns_each_episode_same_work(self):
        titles = {
            W(f"[DBD-Raws][家里蹲吸血姬的苦闷][{ep:02d}][1080P][BDRip][HEVC-10bit][FLAC]")
            for ep in range(1, 13)
        }
        self.assertEqual(titles, {"家里蹲吸血姬的苦闷"})

    def test_pv_also_maps_to_same_work(self):
        name = "[DBD-Raws][家里蹲吸血姬的苦闷][PV][01][1080P][BDRip][HEVC-10bit][FLAC]"
        self.assertEqual(W(name), "家里蹲吸血姬的苦闷")

    def test_chinese_release_group_is_not_taken_as_work(self):
        # 多个中文方括号段时取最长的（作品名通常比字幕组名长）
        self.assertEqual(W("[字幕组][某番名][12][1080P]"), "某番名")

    def test_clean_chinese_title_unchanged(self):
        self.assertEqual(W("更衣人偶坠入爱河第二季"), "更衣人偶坠入爱河第二季")

    def test_foreign_title_with_trailing_episode_stripped(self):
        # sync 会传入 episode_no；恰好等于末尾数字才剥，魔王2099 不受影响
        self.assertEqual(W("Kaichou wa Maid-sama! 02", 2), "Kaichou wa Maid-sama!")
        self.assertEqual(W("魔王2099", None), "魔王2099")

    def test_single_bracket_title_not_split(self):
        # 作品名自带一对方括号、没有其他规格/集号段时保持原样，不误拆
        self.assertEqual(W("[爱的躯壳].La.Belle.1080p"), "[爱的躯壳].La.Belle.1080p")

    def test_empty_and_none(self):
        self.assertEqual(W(""), "")
        self.assertEqual(W(None), "")


if __name__ == "__main__":
    unittest.main()
