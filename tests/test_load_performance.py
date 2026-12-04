"""首屏加载性能优化的回归测试（v0.1.9 后迭代）。

五条优化：
1. 前端两段式渲染：剧集墙 / 媒体库先画占位，再补封面 data URI。
2. 封面索引复用：cover_data_uris 只建一次 cover_index。
3. 磁盘缓存热启动：进程重启后首次点开也能命中，指纹覆盖封面/黑名单/改名。
4. 黑名单谓词编译缓存：词表没变不重复拼 60+ OR 项，SQL 结构不变。
5. 索引补齐：media_files 高频筛选 / 排序列有索引。
"""
from __future__ import annotations

import unittest
from pathlib import Path
from unittest import mock

from app import api, blacklist, config, db
from tests.base import IsolatedDbTestCase

ROOT = Path(__file__).resolve().parent.parent
JS = (ROOT / "web" / "app.js").read_text(encoding="utf-8")


class TwoStageRenderTests(unittest.TestCase):
    """前端先出画面：占位渲染必须发生在封面 await 之前。"""

    def test_poster_wall_renders_placeholder_before_meta_and_cover(self):
        a = JS.index("async function loadPosterWall")
        b = JS.index("async function refreshPosterCoverCard", a)
        fn = JS[a:b]
        first_render = fn.index("renderPosterCards()")
        jobs_at = fn.index("const jobs = []")
        self.assertLess(first_render, jobs_at, "剧集墙必须先画占位再并行取标注/封面")
        self.assertIn("Promise.all(jobs)", fn)
        # 首屏占位不能拿文件名当 img src（data.covers 是文件名，不是 data URI）
        self.assertIn("posterState.covers = {};", fn)

    def test_media_library_cards_paint_placeholder_before_cover_await(self):
        fn = JS[JS.index("if (mode === 'cards')"):JS.index("if (count) count.textContent =\n    `库内")]
        # 两段式渲染：先 paint(cached) 用已缓存的封面画首帧，缺的再 await coverUris
        # 局部 patch。Rust 化后缓存封面直接在首帧画出，不再 paint 空占位。
        paint_at = fn.index("paint(cached)")
        await_at = fn.index("await coverUris(titles")
        self.assertLess(paint_at, await_at, "媒体库必须先 paint 首帧再 await 缺封面")
        # 旧的提前 await（paint 之前就转换全部封面）必须消失
        self.assertNotIn("data.covers = await coverUris(titles);\n    if (count)", fn)


class CoverIndexReuseTests(IsolatedDbTestCase):
    """封面索引只建一次，不再每张卡重算全部 subjects。"""

    def test_cover_data_uris_builds_index_once(self):
        from app import covers
        self.tmp.joinpath("covers").mkdir(exist_ok=True)
        raw = (b"\xff\xd8\xff" + b"x" * 1024)
        for name in ("a.jpg", "b.jpg"):
            (self.tmp / "covers" / name).write_bytes(raw)
        db.execute("INSERT INTO subjects(title_cn, cover_local, source) VALUES (?,?,?)",
                   ("作品甲", "a.jpg", "manual"))
        db.execute("INSERT INTO subjects(title_cn, cover_local, source) VALUES (?,?,?)",
                   ("作品乙", "b.jpg", "manual"))
        calls = {"n": 0}
        real = covers.cover_index

        def counting(entries):
            calls["n"] += 1
            return real(entries)

        with mock.patch.object(covers, "cover_index", side_effect=counting):
            api.Api().cover_data_uris(["作品甲", "作品乙"])
        self.assertEqual(calls["n"], 1, "两张封面只应建一次索引")

    def test_resolve_cover_accepts_prebuilt_index(self):
        from app import covers
        (config.DATA_DIR / "covers").mkdir(exist_ok=True)
        (config.DATA_DIR / "covers" / "s2.jpg").write_bytes(b"\xff\xd8\xff" + b"x" * 1024)
        entries = [("间谍过家家 第二季", "s2.jpg")]
        index = covers.cover_index(entries)
        self.assertEqual(covers.resolve_cover("间谍过家家 第二季", entries, index=index), "s2.jpg")
        # 不传 index 时行为不变（向后兼容）
        self.assertEqual(covers.resolve_cover("间谍过家家 第二季", entries), "s2.jpg")


class ViewDiskCacheTests(IsolatedDbTestCase):
    """磁盘缓存：指纹覆盖所有影响结果的因素，重启可读、变更即失效。"""

    def setUp(self):
        super().setUp()
        self.api = api.Api()

    def test_wall_cache_survives_fresh_api_instance(self):
        self.media("Show - 01.mkv", title_guess="Show")
        first = self.api.get_poster_wall({})
        self.assertTrue(first["cards"])
        # 模拟进程重启：新 Api 实例 + 清空进程内缓存，磁盘缓存仍在
        api._MEDIA_CACHE.clear()
        fresh = api.Api().get_poster_wall({})
        self.assertEqual([c["title"] for c in fresh["cards"]],
                         [c["title"] for c in first["cards"]])
        cache_files = list((config.DATA_DIR / api._VIEW_CACHE_DIR).glob("wall-*.json"))
        self.assertTrue(cache_files, "应落盘一份墙缓存")

    def test_cover_change_invalidates_wall_cache(self):
        self.media("Show - 01.mkv", title_guess="Show")
        self.api.get_poster_wall({})
        fp_before = api._view_fingerprint()
        (config.DATA_DIR / "covers").mkdir(exist_ok=True)
        (config.DATA_DIR / "covers" / "new.jpg").write_bytes(b"\xff\xd8\xff" + b"x" * 1024)
        self.assertNotEqual(api._view_fingerprint(), fp_before,
                            "新增封面文件必须改变指纹，否则墙缓存复活旧封面")

    def test_blacklist_change_invalidates_wall_cache(self):
        self.media("Show - 01.mkv", title_guess="Show")
        self.api.get_poster_wall({})
        fp_before = api._view_fingerprint()
        db.set_setting("video_blacklist", "show")
        self.assertNotEqual(api._view_fingerprint(), fp_before,
                            "黑名单词表变化必须改变指纹")

    def test_work_label_change_invalidates_wall_cache(self):
        self.media("Show - 01.mkv", title_guess="Show")
        self.api.get_poster_wall({})
        fp_before = api._view_fingerprint()
        db.set_setting(api._WORK_LABELS_KEY, '{"series::Show":"新名字"}')
        self.assertNotEqual(api._view_fingerprint(), fp_before,
                            "手改作品名必须改变指纹")

    def test_options_are_part_of_cache_key(self):
        self.media("Alpha - 01.mkv", title_guess="Alpha")
        self.media("Beta - 01.mkv", title_guess="Beta")
        all_fp = ('{}', api._view_fingerprint())
        kw_fp = ('{"keyword": "alpha"}', api._view_fingerprint())
        self.assertNotEqual(api._view_cache_path("wall", all_fp),
                            api._view_cache_path("wall", kw_fp),
                            "不同筛选条件应落到不同的磁盘缓存文件")
        # 两条不同筛选都返回成功，验证共用同一套逻辑但各走各的缓存
        self.assertTrue(self.api.get_poster_wall({})["ok"])
        self.assertTrue(self.api.get_poster_wall({"keyword": "alpha"})["ok"])


class BlacklistClauseCacheTests(IsolatedDbTestCase):
    """编译谓词缓存：命中一致、SQL 结构与参数数量不变、词表变化自动失效。"""

    def test_repeated_clause_is_cached_but_equivalent(self):
        first = blacklist.sql_clause("f")
        second = blacklist.sql_clause("f")
        self.assertEqual(first, second)
        # 缓存返回的参数是新 list，调用方修改不污染缓存
        second[1].append("polluted")
        third = blacklist.sql_clause("f")
        self.assertEqual(len(third[1]), len(first[1]))

    def test_clause_shape_unchanged(self):
        clause, params = blacklist.sql_clause("f")
        self.assertIn("f.filename", clause)
        self.assertIn("title_guess", clause)
        self.assertIn("title_cn", clause)
        self.assertTrue(clause.startswith("NOT ("))
        expected = sum(9 if blacklist._is_short_ascii(kw) else 3
                       for kw in blacklist.keywords())
        self.assertEqual(len(params), expected)

    def test_clause_changes_after_settings_write(self):
        before = blacklist.sql_clause("f")[0]
        db.set_setting("video_blacklist", "新词表xyz")
        after = blacklist.sql_clause("f")[0]
        self.assertNotEqual(before, after, "写库后 version 变化，缓存应失效重编")


class SchemaIndexTests(IsolatedDbTestCase):
    """高频筛选 / 排序列必须有索引，否则全表扫描 + 临时排序。"""

    def test_media_files_has_filter_and_sort_indexes(self):
        names = {r["name"] for r in db.rows("PRAGMA index_list(media_files)")}
        self.assertIn("ix_media_filename_nocase", names)
        self.assertIn("ix_media_dir", names)
        self.assertIn("ix_media_title_cn", names)

    def test_order_by_nocase_uses_index(self):
        plan = "\n".join(str(r) for r in db.rows(
            "EXPLAIN QUERY PLAN SELECT id FROM media_files ORDER BY filename COLLATE NOCASE ASC"))
        self.assertNotIn("TEMP B-TREE", plan.upper(), "NOCASE 排序不应建临时 B 树")


if __name__ == "__main__":
    unittest.main()
