"""从播放记录同步：按作品合并成一条区间行，不再「每集一条」。"""
from __future__ import annotations

import unittest

from app import api, db
from tests.base import IsolatedDbTestCase


class SyncDedupeTests(IsolatedDbTestCase):
    def setUp(self):
        super().setUp()
        self.api = api.Api()

    def _completed(self, filename, title, season=None, episode=None):
        item = self.media(
            filename, title_guess=title, season_no=season, episode_no=episode
        )
        db.execute(
            "INSERT INTO watch_progress(file_id, position_ms, completed) VALUES (?, 60000, 1)",
            (item["id"],),
        )
        return item

    def _rows(self):
        return db.rows(
            "SELECT * FROM watched_list ORDER BY episode_from, id"
        )

    def test_twelve_episodes_become_one_range_row(self):
        for ep in range(1, 13):
            self._completed(f"Show - {ep:02d}.mkv", "Show", 1, ep)
        result = self.api.sync_watched_from_history()
        self.assertEqual(result["added"], 1)
        rows = self._rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual((rows[0]["episode_from"], rows[0]["episode_to"]), (1, 12))
        self.assertEqual(rows[0]["source"], "playback")

    def test_second_sync_is_idempotent(self):
        for ep in (1, 2, 3):
            self._completed(f"Show - {ep:02d}.mkv", "Show", 1, ep)
        self.api.sync_watched_from_history()
        again = self.api.sync_watched_from_history()
        self.assertEqual(again["added"], 0)
        self.assertEqual(again["merged"], 0)
        self.assertEqual(len(self._rows()), 1)

    def test_existing_manual_range_is_extended_not_duplicated(self):
        db.execute(
            "INSERT INTO watched_list(title, title_cn, season_no, episode_from, episode_to, source) "
            "VALUES ('Show', 'Show', 1, 1, 3, 'manual')"
        )
        for ep in (2, 4):
            self._completed(f"Show - {ep:02d}.mkv", "Show", 1, ep)
        result = self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1, "同一作品同季只能有一行")
        self.assertEqual((rows[0]["episode_from"], rows[0]["episode_to"]), (1, 4))
        self.assertEqual(result["updated"], 1)

    def test_whole_series_null_range_covers_everything(self):
        db.execute(
            "INSERT INTO watched_list(title, title_cn, season_no, episode_from, episode_to, source) "
            "VALUES ('Show', 'Show', 1, NULL, NULL, 'manual')"
        )
        for ep in (1, 2, 3):
            self._completed(f"Show - {ep:02d}.mkv", "Show", 1, ep)
        self.api.sync_watched_from_history()
        self.assertEqual(len(self._rows()), 1)

    def test_old_per_episode_playback_rows_are_merged(self):
        for ep in range(1, 6):
            db.execute(
                "INSERT INTO watched_list(title, title_cn, season_no, episode_from, episode_to, source) "
                "VALUES ('Old', 'Old', 1, ?, ?, 'playback')",
                (ep, ep),
            )
        result = self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1, "旧版每集一条必须合并成一行")
        self.assertEqual(result["merged"], 4)
        self.assertEqual((rows[0]["episode_from"], rows[0]["episode_to"]), (1, 5))

    def test_merge_keeps_user_edited_row(self):
        db.execute(
            "INSERT INTO watched_list(title, title_cn, season_no, episode_from, episode_to, source, match_by) "
            "VALUES ('Old', '旧番中文名', 1, 1, 1, 'playback', 'user')"
        )
        db.execute(
            "INSERT INTO watched_list(title, title_cn, season_no, episode_from, episode_to, source, match_by) "
            "VALUES ('Old', 'Old', 1, 2, 2, 'playback', 'none')"
        )
        self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["title_cn"], "旧番中文名")
        self.assertEqual(rows[0]["match_by"], "user")

    def test_different_seasons_stay_separate(self):
        for ep in (1, 2):
            self._completed(f"Show S01 - {ep:02d}.mkv", "Show", 1, ep)
        for ep in (1, 2):
            self._completed(f"Show S02 - {ep:02d}.mkv", "Show", 2, ep)
        self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 2)
        self.assertEqual([r["season_no"] for r in rows], [1, 2])

    def test_manual_rows_of_other_titles_are_untouched(self):
        db.execute(
            "INSERT INTO watched_list(title, title_cn, source) VALUES ('用户手动导入', '手动', 'manual')"
        )
        self._completed("Show - 01.mkv", "Show", 1, 1)
        self.api.sync_watched_from_history()
        titles = [r["title"] for r in self._rows()]
        self.assertIn("用户手动导入", titles)
        self.assertEqual(len(titles), 2)

    def test_episodeless_file_creates_null_range_row_once(self):
        self._completed("Show Movie.mkv", "Show Movie")
        self.api.sync_watched_from_history()
        self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1)
        self.assertIsNone(rows[0]["episode_from"])
        self.assertIsNone(rows[0]["episode_to"])

    def test_release_bracket_filenames_merge_into_one_work(self):
        """发布组命名 [组][片名][ nn ][规格]：每集各插一条的回归用例。

        真实库里 media_files 的 title_guess/title_cn 是整串文件名、episode_no 为
        NULL，同步前若不剥出作品名，01/02 各成一条。同一部必须聚合成一行，且
        写库的 title/title_cn 是干净作品名。
        """
        names = [
            f"[DBD-Raws][家里蹲吸血姬的苦闷][{ep}][1080P][BDRip][HEVC-10bit][FLAC]"
            for ep in (1, 2, 3)
        ]
        for name in names:
            self._completed(name + ".mkv", name)
        result = self.api.sync_watched_from_history()
        self.assertEqual(result["added"], 1)
        rows = self._rows()
        self.assertEqual(len(rows), 1, "同一部番只能有一行")
        self.assertEqual(rows[0]["title"], "家里蹲吸血姬的苦闷")
        self.assertEqual(rows[0]["title_cn"], "家里蹲吸血姬的苦闷")

    def test_legacy_release_bracket_rows_are_merged_and_renamed(self):
        """已落库的两条整串 playback 行要合并成一条并归一标题。"""
        for ep in (1, 2):
            name = f"[DBD-Raws][家里蹲吸血姬的苦闷][{ep:02d}][1080P][BDRip][HEVC-10bit][FLAC]"
            db.execute(
                "INSERT INTO watched_list(title, title_cn, source, match_by, note) "
                "VALUES (?, ?, 'playback', 'native', '')", (name, name),
            )
        result = self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1, "旧的两条整串行必须合并")
        self.assertEqual(result["merged"], 1)
        self.assertEqual(rows[0]["title"], "家里蹲吸血姬的苦闷")

    def test_null_episode_field_fills_range_from_filename(self):
        """老库 episode_no 为 NULL：从文件名 [01] 兜底算出区间，不再空白。"""
        for ep in (1, 3, 6):
            name = f"[DBD-Raws][家里蹲吸血姬的苦闷][{ep:02d}][1080P][BDRip][HEVC-10bit][FLAC]"
            self._completed(name + ".mkv", name)   # episode_no 默认 None
        result = self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(result["added"], 1)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["title"], "家里蹲吸血姬的苦闷")
        self.assertEqual((rows[0]["episode_from"], rows[0]["episode_to"]), (1, 6))

    def test_existing_playback_null_range_is_backfilled(self):
        """已落库的 playback NULL 行，下次同步拿到集号要回填（用户报的场景）。"""
        name = "[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P][BDRip][HEVC-10bit][FLAC]"
        db.execute(
            "INSERT INTO watched_list(title, title_cn, source, match_by) "
            "VALUES (?, ?, 'playback', 'native')", (name, name),
        )
        for ep in (1, 2, 6):
            fname = name.replace("[01]", f"[{ep:02d}]")
            self._completed(fname + ".mkv", fname)
        result = self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(result["updated"], 1)
        self.assertEqual((rows[0]["episode_from"], rows[0]["episode_to"]), (1, 6))

    def test_manual_whole_series_null_range_stays_untouched(self):
        """手动导入的整部行（source=manual）NULL 区间表示「整部看过」，不被回填。"""
        db.execute(
            "INSERT INTO watched_list(title, title_cn, source) VALUES (?, ?, 'manual')",
            ("家里蹲吸血姬的苦闷", "家里蹲吸血姬的苦闷"),
        )
        name = "[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P]"
        self._completed(name + ".mkv", name)
        result = self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1)
        self.assertIsNone(rows[0]["episode_from"])
        self.assertIsNone(rows[0]["episode_to"])
        self.assertEqual(result["added"], 0)

    def test_release_bracket_user_renamed_row_keeps_its_title(self):
        """用户手改过标题（match_by=user）的行不因合并被覆盖。"""
        db.execute(
            "INSERT INTO watched_list(title, title_cn, source, match_by) "
            "VALUES (?, ?, 'playback', 'user')",
            ("[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P]", "我改的名字"),
        )
        db.execute(
            "INSERT INTO watched_list(title, title_cn, source, match_by) "
            "VALUES (?, ?, 'playback', 'native')",
            ("[DBD-Raws][家里蹲吸血姬的苦闷][02][1080P]",
             "[DBD-Raws][家里蹲吸血姬的苦闷][02][1080P]"),
        )
        self.api.sync_watched_from_history()
        rows = self._rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["title_cn"], "我改的名字")
        self.assertEqual(rows[0]["match_by"], "user")


if __name__ == "__main__":
    unittest.main()
