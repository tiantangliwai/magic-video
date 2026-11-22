"""封面后台抓取：解析规则、缓存、降级、非定时性与 data URI 契约。"""
from __future__ import annotations

import unittest
from unittest import mock

from app import covers
from tests.base import IsolatedDbTestCase

from app.api import Api

AGEDM_HTML = """
<main>
<div class="card cata_video_item py-4">
  <div class="video_cover"><div class="video_cover_wrapper">
    <a href="http://www.agedm.io/detail/20230207" class="d-block" title="葬送的芙莉莲"><img class="video_thumbs lazyload" src="https://img.example/thumb.jpg" data-original="https://img.example/hd.jpg" alt="葬送的芙莉莲"></a>
  </div></div>
  <h5 class="card-title"><a href="#">葬送的芙莉莲</a></h5>
</div>
<div class="card cata_video_item py-4">
  <a href="#" title="完全不相干的作品"><img class="video_thumbs" src="https://img.example/other.jpg"></a>
</div>
</main>
"""
SEED_HTML = """
<a target="_blank" title="间谍过家家" class="image" href="/movies/1/"><img src="https://sh1.example/p1.webp" alt="间谍过家家"></a>
<a target="_blank" title="别的电影" class="image" href="/movies/2/"><img src="https://sh1.example/p2.webp" alt="别的电影"></a>
"""


class CoverParseTests(unittest.TestCase):

    def test_agedm_picks_matching_title_and_hd_first(self):
        hit = covers.parse_agedm(AGEDM_HTML, "葬送的芙莉莲")
        self.assertIsNotNone(hit)
        self.assertEqual(hit[0][0], "https://img.example/hd.jpg")
        self.assertIn("https://img.example/thumb.jpg", hit[0])
        self.assertEqual(hit[1], "葬送的芙莉莲")

    def test_agedm_no_match_returns_none(self):
        self.assertIsNone(covers.parse_agedm(AGEDM_HTML, "不存在的番剧"))

    def test_seeduck_pairs_title_with_image(self):
        hit = covers.parse_seeduck(SEED_HTML, "间谍过家家")
        self.assertEqual(hit[0], ["https://sh1.example/p1.webp"])

    def test_strip_season_for_search(self):
        self.assertEqual(covers._strip_season("葬送的芙莉莲 第二季"), "葬送的芙莉莲")
        self.assertEqual(covers._strip_season("间谍过家家 S2"), "间谍过家家")

    def test_cover_key_strips_season_and_episode_suffix(self):
        cases = {
            "间谍过家家 第三季": "间谍过家家",
            "葬送的芙莉莲 第二季": "葬送的芙莉莲",
            "Nagasarete Airantou 蓝兰岛漂流记 01": "Nagasarete Airantou 蓝兰岛漂流记",
            "[Group] Show - 12": "[Group] Show",
            "第 08 集": "第 08 集",
            "CLANNAD": "CLANNAD",
            "怪兽8号": "怪兽8号",
            "10天的爱人 10-Day Lover2023": "10天的爱人 10-Day Lover2023",
        }
        for raw, expected in cases.items():
            self.assertEqual(covers.cover_key(raw), expected, raw)

    def test_local_cover_uses_normalized_key_and_legacy_hash(self):
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        covers.cache_path("间谍过家家").write_bytes(b"x" * 1024)
        self.assertTrue(covers.local_cover("间谍过家家 第三季"))
        self.assertTrue(covers.local_cover("间谍过家家 第 12 集"))

    def test_cache_path_is_stable_hash_not_raw_title(self):
        a = covers.cache_path("葬送的芙莉莲/第二季")
        b = covers.cache_path("葬送的芙莉莲/第二季")
        self.assertEqual(a, b)
        self.assertTrue(a.name.endswith(".jpg"))
        self.assertNotIn("葬送", a.name)


class CoverFlowTests(IsolatedDbTestCase):

    def tearDown(self):
        # start_job 用 mock 掉 Thread 时不会跑 work()，需要手动复位模块级状态，
        # 否则会污染后续用例（running 一直是 True）
        with covers._job_lock:
            covers._JOB.update(running=False, cancel=False, done=0, ok=0, failed=0)
        super().tearDown()

    def test_fetch_one_uses_cache_without_network(self):
        config_dir = covers.config.COVER_DIR
        config_dir.mkdir(parents=True, exist_ok=True)
        p = covers.cache_path(" CLANNAD ")
        p.write_bytes(b"x" * 1024)
        with mock.patch.object(covers, "search_cover", side_effect=AssertionError("不应联网")):
            r = covers.fetch_one("CLANNAD")
        self.assertTrue(r["ok"])
        self.assertTrue(r["cached"])

    def test_fetch_one_tries_all_candidate_urls(self):
        with mock.patch.object(covers, "search_cover", return_value={
                "ok": True, "urls": ["http://a/1.jpg", "http://b/2.jpg"],
                "source": "agedm", "hit": "X"}), \
             mock.patch.object(covers, "download_cover", side_effect=[False, True]) as dl, \
             mock.patch.object(covers, "save_cover_record") as save:
            r = covers.fetch_one("某作品", force=True)
        self.assertTrue(r["ok"])
        self.assertEqual(dl.call_count, 2)
        save.assert_called_once()

    def test_fetch_one_degrades_when_no_match(self):
        with mock.patch.object(covers, "search_cover", return_value={"ok": False, "error": "无"}), \
             mock.patch.object(covers, "download_cover") as dl:
            r = covers.fetch_one("某作品", force=True)
        self.assertFalse(r["ok"])
        dl.assert_not_called()

    def test_cover_map_only_includes_cached(self):
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        covers.cache_path("A").write_bytes(b"x" * 1024)
        out = covers.cover_map(["A", "B"])
        self.assertIn("A", out)
        self.assertNotIn("B", out)

    def test_resolve_cover_bridges_card_title_and_fetched_title(self):
        """抓取标题带季标记、卡片标题不带时，仍要能显示同一张封面。"""
        from app import db
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        saved = covers.cache_path("间谍过家家 第三季").name
        (covers.config.COVER_DIR / saved).write_bytes(b"x" * 1024)
        db.execute(
            "INSERT INTO subjects(title_cn, cover_local, source, confidence, created_at, updated_at) "
            "VALUES (?, ?, 'agedm', 0.5, ?, ?)",
            ("间谍过家家 第三季", saved, "2026-01-01", "2026-01-01"),
        )
        self.assertEqual(covers.resolve_cover("间谍过家家 第三季"), saved)
        self.assertEqual(covers.resolve_cover("间谍过家家"), saved)
        self.assertEqual(covers.cover_map(["间谍过家家"]).get("间谍过家家"), saved)
        out = Api().cover_data_uris(["间谍过家家"])
        self.assertTrue(out["间谍过家家"].startswith("data:image/jpeg;base64,"))

    def test_resolve_cover_ignores_missing_files(self):
        from app import db
        db.execute(
            "INSERT INTO subjects(title_cn, cover_local, source, confidence, created_at, updated_at) "
            "VALUES ('幽灵作品', 'not-there.jpg', 'agedm', 0.5, '2026-01-01', '2026-01-01')"
        )
        self.assertEqual(covers.resolve_cover("幽灵作品"), "")

    def test_status_is_not_running_by_default(self):
        self.assertFalse(covers.status()["running"])

    def test_cover_titles_deduplicates_and_includes_watched(self):
        self.media("A - 01.mkv", title_cn="作品A")
        self.media("A - 02.mkv", title_cn="作品A")
        self.execute = None
        from app import db
        db.execute("INSERT INTO watched_list(title) VALUES ('看过的作品B')")
        titles = covers.cover_titles()
        self.assertEqual(titles.count("作品A"), 1)
        self.assertIn("看过的作品B", titles)

    def test_clean_candidate_rejects_junk_ids_and_release_tags(self):
        self.assertEqual(covers.clean_candidate("FC2PPV-3094718"), "")
        self.assertEqual(covers.clean_candidate("SSIS-12345"), "")
        self.assertEqual(covers.clean_candidate("[Group] Show [1080p].mkv"), "")
        self.assertEqual(covers.clean_candidate("CLANNAD"), "CLANNAD")

    def test_clean_candidate_rejects_marker_only_rows_from_real_list(self):
        # 用户真实清单里有大量「S01 （完）」「- 完」「剧场版 （完）」这类残缺行
        for junk in ("- 完", "Q - 完", "S01 （完）", "剧场版 （完）", "- （完）", "\u200c- 完"):
            self.assertEqual(covers.clean_candidate(junk), "", junk)
        for good in ("间谍过家家 第二季", "CLANNAD After Story （完）", "门徒", "redline"):
            self.assertEqual(covers.clean_candidate(good), good.strip("\u200c").strip(), good)

    def test_cover_titles_prioritizes_chinese_names_from_watched_list(self):
        # 英文文件名在本地库里数量极多，但刮削源只对中文名有稳定结果。
        # 临时目录名带随机后缀，偶尔会碰巧通过 clean_candidate() 变成剧集墙卡片标题
        # （tier 0）而让本用例偶发失败；这里钉掉卡片标题，专门验证清单中文名的优先级。
        # 卡片标题本身的优先级由 test_cover_titles_puts_poster_card_labels_first 覆盖。
        for i in range(12):
            self.media(f"Goblin Slayer - {i:02d}.mkv", title_guess="Goblin Slayer")
        from app import db
        db.execute("INSERT INTO watched_list(title, title_cn) VALUES ('原文本', '葬送的芙莉莲')")
        with mock.patch.object(covers, "poster_labels", return_value=[]):
            titles = covers.cover_titles()
        self.assertEqual(titles[0], "葬送的芙莉莲")
        self.assertIn("Goblin Slayer", titles)

    def test_cover_titles_puts_poster_card_labels_first(self):
        # 封面缓存按抓取标题哈希，只有先抓卡片标题才能在剧集墙直接显示
        for i in range(3):
            self.media(f"Frieren - {i:02d}.mkv", title_cn="葬送的芙莉莲")
        from app import db
        db.execute("INSERT INTO watched_list(title) VALUES ('别的中文作品')")
        self.assertEqual(covers.cover_titles()[0], "葬送的芙莉莲")

    def test_cover_titles_drops_junk_ids(self):
        from app import db
        db.execute("INSERT INTO watched_list(title) VALUES ('FC2PPV-3094718')")
        self.assertNotIn("FC2PPV-3094718", covers.cover_titles())

    def test_start_job_is_one_shot_and_not_scheduled(self):
        """必须用户主动触发；不能有任何自动启动/定时逻辑。"""
        import inspect
        import app.covers as mod
        src = inspect.getsource(mod)
        self.assertIn("def start_job", src)
        self.assertNotIn("Timer(", src)
        self.assertNotIn("schedule", src.lower().replace("scheduled", ""))  # 允许文档里出现「非定时」字样
        with mock.patch.object(covers, "cover_titles", return_value=["A"]), \
             mock.patch.object(covers, "fetch_one", return_value={"ok": True, "cached": True, "file": "a.jpg"}), \
             mock.patch.object(covers.threading, "Thread") as thread:
            r = covers.start_job()
        self.assertTrue(r["ok"])
        thread.assert_called_once()
        self.assertTrue(thread.call_args.kwargs["daemon"])


class CoverApiContractTests(IsolatedDbTestCase):

    def test_cover_data_uris_returns_data_uri(self):
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        covers.cache_path("电锯人").write_bytes(b"\xff\xd8\xff" + b"x" * 700)
        api = Api()
        out = api.cover_data_uris(["电锯人", "未缓存"])
        self.assertTrue(out["电锯人"].startswith("data:image/jpeg;base64,"))
        self.assertNotIn("未缓存", out)

    def test_everything_capabilities_reports_es_missing(self):
        from app import everything
        cap = everything.capabilities()
        self.assertTrue(cap["library_fallback"])
        self.assertIn("es_available", cap)


class CoverThumbnailTests(IsolatedDbTestCase):
    """海报墙缩略图：把 1MB+ 原图压到几十 KB，避免 300+ 张卡跨进程传输卡死 WebView。"""

    def _make_jpeg(self, size=(1200, 1600)):
        from PIL import Image
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        img = Image.new("RGB", size, (70, 120, 200))
        for x in range(0, size[0], 40):
            for y in range(0, size[1], 40):
                img.putpixel((min(x, size[0] - 1), min(y, size[1] - 1)),
                             ((x * 3) % 256, (y * 7) % 256, (x + y) % 256))
        path = covers.config.COVER_DIR / "big.jpg"
        img.save(path, "JPEG", quality=95)
        return path

    def test_thumb_shrinks_image_and_is_data_uri(self):
        path = self._make_jpeg()
        uri = covers.thumb_data_uri("big.jpg", path)
        self.assertTrue(uri.startswith("data:image/jpeg;base64,"))
        raw = __import__("base64").b64decode(uri.split(",", 1)[1])
        self.assertLess(len(raw), 60 * 1024, "缩略图应远小于原图")
        from PIL import Image
        import io
        im = Image.open(io.BytesIO(raw))
        self.assertLessEqual(max(im.size), covers.THUMB_MAX_EDGE)
        self.assertAlmostEqual(im.size[0] / im.size[1], 1200 / 1600, delta=0.02)

    def test_thumb_cache_reused_and_invalidated_on_change(self):
        path = self._make_jpeg()
        covers.thumb_data_uri("big.jpg", path)
        thumbs = list((covers.config.DATA_DIR / "thumbs").glob("*.jpg"))
        self.assertEqual(len(thumbs), 1)
        # 同一张图再取：不新增缩略图文件
        covers.thumb_data_uri("big.jpg", path)
        self.assertEqual(len(list((covers.config.DATA_DIR / "thumbs").glob("*.jpg"))), 1)
        # 原图改内容（mtime/size 变）后签名变化，生成第二份，不复用旧图
        self._make_jpeg(size=(1000, 1400))
        import time
        time.sleep(0.01)
        path.write_bytes(path.read_bytes() + b"\xff\xd9")
        covers.thumb_data_uri("big.jpg", path)
        self.assertEqual(len(list((covers.config.DATA_DIR / "thumbs").glob("*.jpg"))), 2)

    def test_thumb_rejects_path_outside_cover_dir(self):
        path = self._make_jpeg()
        out = covers.config.DATA_DIR / "evil.jpg"
        out.write_bytes(path.read_bytes())
        with self.assertRaises(ValueError):
            covers.thumb_data_uri("evil.jpg", out)

    def test_cover_data_uris_uses_thumb(self):
        from app import api, db
        path = self._make_jpeg()
        saved = covers.cache_path("大图测试").name
        (covers.config.COVER_DIR / saved).write_bytes(path.read_bytes())
        db.execute(
            "INSERT INTO subjects(title_cn, cover_local, source, confidence, created_at, updated_at) "
            "VALUES (?, ?, 'agedm', 0.5, ?, ?)",
            ("大图测试", saved, "2026-01-01", "2026-01-01"),
        )
        out = api.Api().cover_data_uris(["大图测试"])
        # 真图走缩略图：体积被压下来（原图 > 100KB）
        self.assertLess(len(out.get("大图测试", "")), 90 * 1024,
                        "cover_data_uris 应下发缩略图而非原图")


class ShortTitleFuzzyTests(IsolatedDbTestCase):
    """短标题封面不能被模糊兜底糊到别的作品（用户 2026-11-19 反馈）。

    K s1/s2 拿到《花宵道中》的图（"Skin" 含字母 k）、「破」拿到《天元突破》、
    「终」拿到《终结的炽天使》。根因是兜底用裸子串 ``a in norm or norm in a``，
    1-2 字标题几乎必然误命中。修复后短标题只允许精确相等。
    """

    def setUp(self):
        super().setUp()
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        # 造几张真实存在的封面文件（_cover_file_ok 要求 >512 字节）
        self.entries = []
        for title, fname in (
            ("花宵道中 A Courtesan With Flowered Skin AC3 日语中字", "huaxiao.jpg"),
            ("天元突破 Tengen Toppa Gurren Lagann", "tengen.jpg"),
            ("终结的炽天使", "chisheng.jpg"),
            ("葬送的芙莉莲", "frieren.jpg"),
        ):
            (covers.config.COVER_DIR / fname).write_bytes(b"x" * 1024)
            self.entries.append((title, fname))

    def test_single_letter_does_not_hit_substring(self):
        out = covers.resolve_cover_many(
            [("K", ["K"]), ("Q", ["Q"])], self.entries)
        # K/Q 没有自己的封面，不能被花宵道中（含 k）等糊上去
        self.assertNotIn("K", out)
        self.assertNotIn("Q", out)

    def test_single_cjk_does_not_hit_substring(self):
        out = covers.resolve_cover_many(
            [("终", ["终"]), ("破", ["破"])], self.entries)
        # 「终」不能糊到「终结的炽天使」，「破」不能糊到「天元突破」
        self.assertNotIn("终", out)
        self.assertNotIn("破", out)

    def test_exact_short_title_still_hits(self):
        # 短标题自己的精确封面仍要命中（不是一刀切禁掉所有短标题）
        entries = self.entries + [("K", "k-own.jpg")]
        (covers.config.COVER_DIR / "k-own.jpg").write_bytes(b"x" * 1024)
        out = covers.resolve_cover_many([("K", ["K"])], entries)
        self.assertEqual(out.get("K"), "k-own.jpg")

    def test_normal_title_fuzzy_still_works(self):
        # 长标题的模糊兜底不能因修复而失效
        out = covers.resolve_cover_many(
            [("葬送的芙莉莲 第二季", ["葬送的芙莉莲 第二季"])], self.entries)
        # 带季标题走 base 回落命中作品级封面
        self.assertEqual(out.get("葬送的芙莉莲 第二季"), "frieren.jpg")

    def test_fuzzy_match_rejects_short_substring(self):
        # 抓取侧同样：短词子串不再认，长词包含仍认
        self.assertFalse(covers._fuzzy_match("K", "花宵道中 A Courtesan With Flowered Skin"))
        self.assertFalse(covers._fuzzy_match("破", "天元突破"))
        self.assertTrue(covers._fuzzy_match("葬送的芙莉莲第二季", "葬送的芙莉莲"))

    def test_short_subject_does_not_hit_long_candidate(self):
        # 对称：subject 侧是短标题（如「终」）时，不能被长候选「终结的炽天使」反向命中
        (covers.config.COVER_DIR / "short-zhong.jpg").write_bytes(b"x" * 1024)
        out = covers.resolve_cover_many(
            [("终结的炽天使 something", ["终结的炽天使 something"])],
            [("终", "short-zhong.jpg"), ("葬送的芙莉莲", "frieren.jpg")])
        # 长候选不该被短 subject「终」通过 norm in a 糊上去；
        # 但它与「葬送的芙莉莲」也无关，应无命中
        self.assertNotIn("终结的炽天使 something", out)

    def test_trap_not_hijacked_by_short_trap_subject(self):
        # 真实反馈（2026-11-19）：追剧列表「陷阱」与「捏造陷阱」图一样。
        # 根因：捏造陷阱没自己的封面，兜底时裸子串 `陷阱 in 捏造陷阱` 命中短
        # subject「陷阱」。修复后短 subject 禁止被长候选子串命中，两者应分开。
        (covers.config.COVER_DIR / "trap.jpg").write_bytes(b"x" * 1024)
        entries = [("陷阱", "trap.jpg"), ("葬送的芙莉莲", "frieren.jpg")]
        out = covers.resolve_cover_many(
            [("陷阱", ["陷阱"]), ("捏造陷阱", ["捏造陷阱"])], entries)
        # 「陷阱」精确命中自己的图；「捏造陷阱」不该串到它
        self.assertEqual(out.get("陷阱"), "trap.jpg")
        self.assertNotIn("捏造陷阱", out)


class CoverRecordRenameTests(IsolatedDbTestCase):
    """作品改名后封面记录要跟着走（2026-11-19 看过的列表加改名按钮）。"""

    def setUp(self):
        super().setUp()
        covers.config.COVER_DIR.mkdir(parents=True, exist_ok=True)
        (covers.config.COVER_DIR / "ren.jpg").write_bytes(b"x" * 1024)

    def test_record_follows_new_title(self):
        covers.save_cover_record("旧番名", "http://example/x.jpg", "manual", "ren.jpg")
        self.assertEqual(covers.rename_cover_record("旧番名", "新番名"), 1)
        entries = covers.all_cover_entries()
        self.assertEqual(
            covers.resolve_cover_many([("新番名", ["新番名"])], entries).get("新番名"),
            "ren.jpg")
        # 旧名不该再拿到这张图（否则同一张封面挂两个作品键）
        self.assertNotIn(
            "旧番名", covers.resolve_cover_many([("旧番名", ["旧番名"])], entries))

    def test_same_or_empty_title_is_noop(self):
        covers.save_cover_record("同名", "http://example/x.jpg", "manual", "ren.jpg")
        self.assertEqual(covers.rename_cover_record("同名", "同名 "), 0)
        self.assertEqual(covers.rename_cover_record("", "新名"), 0)
        self.assertEqual(covers.rename_cover_record("同名", ""), 0)


if __name__ == "__main__":
    unittest.main()
