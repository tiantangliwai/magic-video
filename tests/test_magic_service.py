"""Rust 迁移阶段 6：magic_service 扩展与 Api 只读方法代理的回归契约。

守护：
1. app/magic_service.pyd 可加载且导出 5 个方法；
2. 5 个只读方法（get_versions/get_stats/get_history/get_watch_stats/
   get_watch_calendar）在隔离库上与 Python 一致；
3. 切换层默认纯 Python、MAGIC_RS_SERVICE=1 走 Rust、.pyd 缺失降级。
全程隔离库 + db_guard，绝不碰真实库 D:/magicvideo/library.db。
"""
from __future__ import annotations

import datetime as dt
import importlib
import importlib.util
import json
import os
import sqlite3
import tempfile
import unittest
import unittest.mock as mock
from pathlib import Path

from tests.base import IsolatedDbTestCase

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_service.pyd"

REQUIRED = ["get_versions", "get_stats", "get_history", "get_watch_stats", "get_watch_calendar",
            "get_work_meta", "get_episode_review", "get_watched_list", "get_directories", "scrape_cache_stats",
            "get_media_files", "get_completed", "get_continue_watching_rows", "media_files_page_rows",
            "media_tree_rows", "media_wall_rows"]
FROZEN_NOW = "2026-11-30 14:35:10"
FROZEN_DT = dt.datetime(2026, 11, 30, 14, 35, 10)


def _load_rust():
    try:
        return importlib.import_module("app.magic_service")
    except ImportError:
        spec = importlib.util.spec_from_file_location("magic_service", PYD)
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        return m


class FrozenDateTime(dt.datetime):
    @classmethod
    def now(cls, tz=None):
        return FROZEN_DT


def _build_db():
    """构造隔离库，返回 (db_path, state, tempdir)。"""
    from app import blacklist, config, db

    td = tempfile.TemporaryDirectory(prefix="magic-service-test-")
    path = str(Path(td.name) / "test.db")
    conn = sqlite3.connect(path)
    conn.executescript(db.SCHEMA)
    for key, val in [
        ("title_lang_pref", "cn"), ("blacklist_enabled", "1"),
        ("video_blacklist", "里番, ipx"), ("video_blacklist_paths", "/tmp/banned"),
    ]:
        conn.execute("INSERT INTO settings(key,value,updated_at) VALUES (?,?,?)", (key, val, FROZEN_NOW))
    media = [
        (1, "a.mkv", "葬送的芙莉莲", "葬送的芙莉莲", 1, 12, 1000),
        (2, "b.mkv", "Fullmetal Alchemist", "钢之炼金术师", 1, 12, 900),
        (3, "c.mkv", "BDrip X264", "BDrip X264", 2, 5, 800),
        (4, "d.mkv", "里番 test", "里番 test", 1, 3, 700),
        (6, "f.mkv", "版本A", "版本A", 1, 7, 500),
        (7, "g.mkv", "版本B", "版本B", 1, 7, 400),
    ]
    for mid, fn, guess, cn, season, ep, size in media:
        conn.execute(
            "INSERT INTO media_files(id,filename,title_guess,title_cn,season_no,episode_no,size,path) "
            "VALUES (?,?,?,?,?,?,?,?)",
            (mid, fn, guess, cn, season, ep, size, f"/media/{fn}"),
        )
    for fid, pos, comp, pct in [(1, 300000, 0, 20), (2, 900000, 1, 100), (6, 0, 0, 0)]:
        conn.execute(
            "INSERT INTO watch_progress(file_id,position_ms,completed,percent,last_played_at) VALUES (?,?,?,?,?)",
            (fid, pos, comp, pct, FROZEN_NOW),
        )
    sessions = [
        (1, 1, "2026-11-30 10:00:00", 300000, 0, 300000, 300000),
        (2, 2, "2026-11-29 09:00:00", 600000, 0, 600000, 600000),
        (3, 3, "2026-11-28 08:00:00", 0, 0, 180000, 180000),
        (4, 4, "2026-11-27 07:00:00", 120000, 0, 120000, 600000),
    ]
    for sid, fid, started, watched, frm, to, mx in sessions:
        conn.execute(
            "INSERT INTO watch_sessions(id,file_id,started_at,watched_ms,from_ms,to_ms,max_ms) VALUES (?,?,?,?,?,?,?)",
            (sid, fid, started, watched, frm, to, mx),
        )
    for tid, title in [(1, "葬送的芙莉莲"), (2, "钢之炼金术师")]:
        conn.execute(
            "INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source,status,imported_at) "
            "VALUES (?,?,?,?,?,?,?,?,?)",
            (tid, title, title, 1, 1, 12, "manual", "watched", FROZEN_NOW),
        )
    conn.execute("UPDATE media_files SET episode_confidence='low', episode_source='bracket' WHERE id IN (3,4)")
    conn.execute(
        "INSERT INTO work_meta(work_key, rating, tags, updated_at) VALUES (?,?,?,?)",
        ("葬送的芙莉莲", 9, "治愈,奇幻", FROZEN_NOW),
    )
    for did, dir_path in [(1, "/media"), (2, "/archive")]:
        conn.execute(
            "INSERT INTO directories(id,path,enabled,file_count,created_at) VALUES (?,?,?,?,?)",
            (did, dir_path, 1, 0, FROZEN_NOW),
        )
    for raw, status, exp in [
        ("old", "hit", "2026-11-01 00:00:00"),
        ("fresh", "miss", "2026-12-01 00:00:00"),
        ("forever", "hit", None),
    ]:
        conn.execute(
            "INSERT INTO scrape_cache(raw_title,status,expires_at,created_at) VALUES (?,?,?,?)",
            (raw, status, exp, FROZEN_NOW),
        )
    conn.commit()
    conn.close()
    with mock.patch.object(config, "DB_PATH", path), mock.patch.object(db, "write_count", lambda: 0):
        blacklist._STATE["version"] = None
        blacklist._CLAUSE_CACHE.clear()
        raw = blacklist._state()
    state = {
        "keywords": raw["keywords"], "norm": raw["norm"],
        "paths": raw["paths"], "enabled": raw["enabled"],
    }
    return path, state, td


def _norm(v):
    return json.loads(json.dumps(v, ensure_ascii=False, default=str))


@unittest.skipUnless(PYD.exists(), "magic_service.pyd 未编译")
class MagicServiceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()
        from app import api as api_mod
        cls.api_mod = api_mod
        cls.api = api_mod.Api.__new__(api_mod.Api)

    def setUp(self):
        self.db_path, self.state, self.td = _build_db()

    def tearDown(self):
        self.td.cleanup()

    def test_01_exports_all(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_get_versions_align(self):
        from app import config
        for fid in [1, 6, 999]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                py = self.api.get_versions(fid)
            self.assertEqual(_norm(py), _norm(self.rust.get_versions(self.db_path, fid)))

    def test_03_get_stats_align(self):
        from app import config
        with mock.patch.object(config, "DB_PATH", self.db_path):
            py = self.api.get_stats()
        self.assertEqual(_norm(py), _norm(self.rust.get_stats(self.db_path, self.state)))

    def test_04_get_history_align(self):
        from app import config, blacklist
        for limit in [100, 2]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                py = self.api.get_history(limit)
            self.assertEqual(_norm(py), _norm(self.rust.get_history(self.db_path, limit, "cn", self.state)))

    def test_05_get_watch_stats_align(self):
        from app import config, blacklist
        for days in [30, 7, 0]:
            with mock.patch.object(config, "DB_PATH", self.db_path), \
                 mock.patch.object(self.api_mod, "datetime", FrozenDateTime):
                blacklist._CLAUSE_CACHE.clear()
                py = self.api.get_watch_stats(days)
            self.assertEqual(_norm(py), _norm(self.rust.get_watch_stats(self.db_path, days, "cn", self.state, FROZEN_NOW)))

    def test_06_get_watch_calendar_align(self):
        from app import config, blacklist
        for month in ["2026-11", "bad"]:
            with mock.patch.object(config, "DB_PATH", self.db_path), \
                 mock.patch.object(self.api_mod, "datetime", FrozenDateTime):
                blacklist._CLAUSE_CACHE.clear()
                py = self.api.get_watch_calendar(month)
            self.assertEqual(_norm(py), _norm(self.rust.get_watch_calendar(self.db_path, month, "cn", self.state, FROZEN_NOW)))

    def test_09_get_work_meta_align(self):
        from app import config
        for keys in [[], ["葬送的芙莉莲"], ["葬送的芙莉莲", "不存在"]]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                py = self.api.get_work_meta(keys)
            self.assertEqual(_norm(py), _norm(self.rust.get_work_meta(self.db_path, keys)))

    def test_10_get_episode_review_align(self):
        from app import config, blacklist
        for limit in [200, 0]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                py = self.api.get_episode_review(limit)
            self.assertEqual(_norm(py), _norm(self.rust.get_episode_review(self.db_path, limit, "cn", self.state)))

    def test_11_get_watched_list_align(self):
        from app import config, blacklist
        for limit, keyword in [(500, ""), (1, ""), (500, "芙莉莲"), (0, "")]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                py = self.api.get_watched_list(limit, keyword)
            self.assertEqual(_norm(py), _norm(self.rust.get_watched_list(self.db_path, limit, keyword, self.state)))

    def test_12_get_directories_align(self):
        from app import config, scanner
        with mock.patch.object(config, "DB_PATH", self.db_path):
            py = scanner.list_directories()
        self.assertEqual(_norm(py), _norm(self.rust.get_directories(self.db_path)))

    def test_13_scrape_cache_stats_align(self):
        from app import config, db, metadata
        with mock.patch.object(config, "DB_PATH", self.db_path), \
             mock.patch.object(db, "now", lambda: FROZEN_NOW):
            py = metadata.scrape_cache_stats()
        self.assertEqual(_norm(py), _norm(self.rust.scrape_cache_stats(self.db_path, FROZEN_NOW)))

    def test_14_get_media_files_align(self):
        from app import config, blacklist
        for keyword, limit in [("", 300), ("芙莉莲", 300), ("mkv", 2)]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                py = self.api.get_media_files(keyword, limit)
            self.assertEqual(_norm(py), _norm(self.rust.get_media_files(self.db_path, keyword, limit, "cn", self.state)))

    def test_15_completed_rows_align(self):
        """get_completed 下沉部分：主体 SQL + blacklist（树 helper 留 Python 不在此对拍）。"""
        from app import config, db, blacklist, api as api_mod
        sql = (
            "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, {expr} AS display_title, "
            "f.season_no, f.episode_no FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
            "WHERE p.completed = 1 ORDER BY p.last_played_at DESC LIMIT ?"
        )
        for limit in [50, 1, 0]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                expr = api_mod._display_title_expr()
                py = blacklist.filter_rows(
                    db.rows(sql.format(expr=expr), (int(limit),)),
                    keys=("display_title", "filename", "title_guess"),
                )
            rs = self.rust.get_completed(self.db_path, limit, "cn", self.state)
            self.assertEqual(_norm(py), _norm(rs))

    def test_16_continue_watching_rows_align(self):
        """get_continue_watching 下沉部分：主体 SQL + blacklist。"""
        from app import config, db, blacklist, api as api_mod
        sql = (
            "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, {expr} AS display_title, "
            "f.season_no, f.episode_no FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
            "WHERE p.completed = 0 AND p.position_ms > 0 AND p.dismissed_at IS NULL "
            "ORDER BY p.last_played_at DESC LIMIT ?"
        )
        for size in [50, 1, 0]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                expr = api_mod._display_title_expr()
                py = blacklist.filter_rows(
                    db.rows(sql.format(expr=expr), (size,)),
                    keys=("display_title", "filename", "title_guess"),
                )
            rs = self.rust.get_continue_watching_rows(self.db_path, size, "cn", self.state)
            self.assertEqual(_norm(py), _norm(rs))

    def test_17_media_files_page_rows_align(self):
        """media_files_page 下沉部分：_media_filters + 主体 SQL + blacklist + 分页元数据。"""
        from app import config, db, blacklist, api as api_mod
        for options, page, size in [
            ({}, 1, 200), ({"keyword": "芙莉莲"}, 1, 200),
            ({"match_state": "matched"}, 1, 200), ({"sort": "name"}, 1, 3),
            ({}, 1, 0), ({}, 2, 2),
        ]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                opt = options or {}
                where, params = api_mod.Api._media_filters(opt)
                ban_sql, ban_params = blacklist.sql_clause("f")
                total_all = int(db.scalar(
                    "SELECT COUNT(*) FROM media_files f" + (f" WHERE {ban_sql}" if ban_sql else ""),
                    tuple(ban_params)) or 0)
                total_before = int(db.scalar(
                    "SELECT COUNT(*) FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id WHERE " + where,
                    tuple(params)) or 0)
                order = api_mod._MEDIA_SORTS.get(
                    str(opt.get("sort") or "newest").strip().lower(), api_mod._MEDIA_SORTS["newest"])
                sql = (f"SELECT f.*, {api_mod._display_title_expr()} AS display_title, "
                       "p.position_ms, p.percent, p.completed, p.last_played_at "
                       "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
                       f"WHERE {where} ORDER BY {order}")
                qp = list(params)
                if size > 0:
                    sql += " LIMIT ? OFFSET ?"
                    qp.extend([size, (page - 1) * size])
                rows = db.rows(sql, tuple(qp))
                kept = blacklist.filter_rows(rows)
                dropped = len(rows) - len(kept)
                if size > 0:
                    total = max(0, total_before - dropped)
                    pages = max(1, (total + size - 1) // size)
                    offset = (page - 1) * size
                    first = offset + 1 if offset < total else 0
                    last = min(offset + size, total) if first else 0
                else:
                    total, pages, first, last = total_before, 1, (1 if total_before else 0), total_before
                py = {"rows": kept, "total": total, "total_all": total_all,
                      "page": page, "page_size": size, "pages": pages, "from": first, "to": last}
            rs = self.rust.media_files_page_rows(self.db_path, options, "cn", self.state, page, size, None)
            self.assertEqual(_norm(py), _norm(rs))

    def test_18_media_tree_rows_align(self):
        """media_tree 下沉部分：_media_filters + 固定 SELECT + blacklist。"""
        from app import config, db, blacklist, api as api_mod
        for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"}, {"sort": "name"}]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                opt = options or {}
                where, params = api_mod.Api._media_filters(opt)
                py = blacklist.filter_rows(db.rows(
                    "SELECT f.id, f.dir_id, f.path, f.filename, f.size, f.title_raw, "
                    "f.title_guess, f.title_cn, f.match_by, f.season_no, f.episode_no, f.year, "
                    f"f.status, f.deleted_at, {api_mod._display_title_expr()} AS display_title, "
                    "p.position_ms, p.percent, p.completed, p.last_played_at "
                    "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
                    "WHERE " + where + " ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC",
                    tuple(params),
                ))
            rs = self.rust.media_tree_rows(self.db_path, options, "cn", self.state, None)
            self.assertEqual(_norm(py), _norm(rs))

    def test_19_media_wall_rows_align(self):
        """media_wall 下沉部分：_media_filters + 固定列集 + blacklist。
        注：get_poster_wall 的整段卡片聚合留 Python，本函数作为共享能力基线。"""
        from app import config, db, blacklist, api as api_mod
        for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"}, {"source": "local"}]:
            with mock.patch.object(config, "DB_PATH", self.db_path):
                blacklist._CLAUSE_CACHE.clear()
                opt = options or {}
                where, params = api_mod.Api._media_filters(opt)
                py = blacklist.filter_rows(db.rows(
                    "SELECT f.id, f.dir_id, f.path, f.filename, f.title_raw, f.title_guess, "
                    "f.title_cn, f.match_by, f.season_no, f.episode_no, f.deleted_at, "
                    f"{api_mod._display_title_expr()} AS display_title, "
                    "p.position_ms, p.percent, p.completed, p.last_played_at "
                    "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
                    "WHERE " + where + " ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC",
                    tuple(params),
                ))
            rs = self.rust.media_wall_rows(self.db_path, options, "cn", self.state, None)
            self.assertEqual(_norm(py), _norm(rs))


class MagicServiceSwitchTests(IsolatedDbTestCase):
    """切换层：默认纯 Python、启用 Rust patch。

    继承隔离基类：_page_e2e_body 自己用 tempfile + mock.patch DB_PATH 建了独立临时库，
    这里是静态隔离契约的兜底（db_isolation 静态扫描要求碰库类必须继承隔离基类）。
    """

    def test_07_default_no_patch(self):
        for k in list(os.environ):
            if k.startswith("MAGIC_RS_"):
                os.environ.pop(k, None)
        spec = importlib.util.spec_from_file_location("api_service_rs_default", ROOT / "app" / "api_service_rs.py")
        # 直接检查：模块导入时 _rust 为 None
        from app import api_service_rs
        self.assertIsNone(api_service_rs._rust)

    def test_08_enabled_patches_api(self):
        if not PYD.exists():
            self.skipTest("magic_service.pyd 未编译")
        os.environ["MAGIC_RS_SERVICE"] = "1"
        try:
            # 重新导入代理模块让 _rust 生效
            import app.api_service_rs as mod
            importlib.reload(mod)
            self.assertIsNotNone(mod._rust)
            # 用假 Api 类验证 patch 替换了 5 个方法
            class FakeApi:
                def get_stats(self):
                    return "python"

            orig = FakeApi.get_stats
            mod._PATCHED = False
            mod.patch(FakeApi)
            self.assertIsNot(FakeApi.get_stats, orig)
        finally:
            os.environ.pop("MAGIC_RS_SERVICE", None)
            importlib.reload(mod)

    def test_09_cw_wrappers_keep_tree_helpers(self):
        """get_completed/get_continue_watching 的 Rust wrapper 保留 Python 树 helper 调用链。"""
        import app.api_service_rs as mod
        rust = mock.MagicMock()
        rust.get_completed.return_value = [{"file_id": 1, "display_title": "A", "last_played_at": "x"}]
        rust.get_continue_watching_rows.return_value = [
            {"file_id": 2, "display_title": "B", "last_played_at": "y"}
        ]
        orig_rust = mod._rust
        orig_patched = mod._PATCHED
        try:
            mod._rust = rust
            mod._PATCHED = False

            class FakeApi:
                def __init__(self):
                    self.attached = []
                    self.followups = []

                def _attach_work_titles(self, rows):
                    self.attached.append(list(rows))
                    return rows

                def _completed_followups(self, size, seen):
                    self.followups.append((size, seen))
                    return []

            mod.patch(FakeApi)
            api = FakeApi()
            with mock.patch.object(mod, "_state", lambda: {}), \
                 mock.patch.object(mod.db, "get_setting", lambda k, d=None: "cn"):
                done = api.get_completed(50)
                cont = api.get_continue_watching(50)
            # 两个 wrapper 各调一次 _attach_work_titles（get_completed + get_continue_watching）
            self.assertEqual([1], [r["file_id"] for r in done])
            # get_continue_watching：Rust 行 → _completed_followups(seen) → sort → slice → _attach_work_titles
            self.assertEqual(1, len(api.followups))
            self.assertEqual(50, api.followups[0][0])
            self.assertEqual({"B"}, api.followups[0][1])
            self.assertEqual(2, len(api.attached))  # 两次 wrapper 各调一次
            self.assertEqual([2], [r["file_id"] for r in cont])
        finally:
            mod._rust = orig_rust
            mod._PATCHED = orig_patched

    def test_10_page_wrapper_e2e_matches_python(self):
        """get_media_files_page 完整返回（Rust 代理）== Python 原版（同一隔离库）。"""
        import app.api_service_rs as mod
        from app import config, db, blacklist, api as api_mod
        if not PYD.exists():
            self.skipTest("magic_service.pyd 未编译")
        # 显式加载 .pyd 作为 wrapper 后端（与 MAGIC_RS_SERVICE 环境变量无关），
        # 在 FakeApi 上 patch，避免污染全局 Api；调用期内 _rust 必须保持为 loaded。
        loaded = _load_rust()
        orig = api_mod.Api.get_media_files_page  # 未 patch 的 Python 原版

        class FakeApi(api_mod.Api):
            def __init__(self):
                pass  # 绕过 __init__ 的 DB/词典副作用

        with mock.patch.object(mod, "_rust", loaded):
            mod._PATCHED = False
            mod.patch(FakeApi)
            self._page_e2e_body(FakeApi, orig, api_mod, config, db, blacklist)

    def _page_e2e_body(self, FakeApi, orig, api_mod, config, db, blacklist):
        with tempfile.TemporaryDirectory(prefix="page-e2e-") as td:
            p = str(Path(td) / "t.db")
            conn = sqlite3.connect(p)
            conn.executescript(db.SCHEMA)
            for key, val in [("title_lang_pref", "cn"), ("blacklist_enabled", "1"),
                             ("video_blacklist", "里番, ipx")]:
                conn.execute("INSERT INTO settings(key,value,updated_at) VALUES (?,?,?)", (key, val, FROZEN_NOW))
            for mid, fn, guess, cn in [(1, "a.mkv", "葬送的芙莉莲", "葬送的芙莉莲"),
                                       (2, "b.mkv", "BDrip X264", "BDrip X264")]:
                conn.execute("INSERT INTO media_files(id,filename,title_guess,title_cn,size,path) VALUES (?,?,?,?,?,?)",
                             (mid, fn, guess, cn, 1000, f"/media/{fn}"))
            conn.execute("INSERT INTO watch_progress(file_id,position_ms,completed,percent,last_played_at) "
                         "VALUES (1,300000,0,20,'2026-11-30 10:00:00')")
            conn.commit()
            conn.close()
            with mock.patch.object(config, "DB_PATH", p), mock.patch.object(db, "write_count", lambda: 0):
                db._INITIALIZED = False
                db._WAL_READY = None
                api_mod._MEDIA_CACHE.clear()
                blacklist._CLAUSE_CACHE.clear()
                a = FakeApi.__new__(FakeApi)
                for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "progress"}, {"sort": "name"}]:
                    api_mod._MEDIA_CACHE.clear()
                    blacklist._CLAUSE_CACHE.clear()
                    py = orig(a, options)
                    api_mod._MEDIA_CACHE.clear()
                    blacklist._CLAUSE_CACHE.clear()
                    rs = a.get_media_files_page(options)
                    self.assertEqual(_norm(py), _norm(rs), f"options={options}")

    def test_11_tree_wrapper_e2e_matches_python(self):
        """get_media_tree 完整返回（Rust 代理）== Python 原版（同一隔离库）。"""
        import app.api_service_rs as mod
        from app import config, db, blacklist, api as api_mod
        if not PYD.exists():
            self.skipTest("magic_service.pyd 未编译")
        loaded = _load_rust()
        orig = api_mod.Api.get_media_tree

        class FakeApi(api_mod.Api):
            def __init__(self):
                pass

        with mock.patch.object(mod, "_rust", loaded):
            mod._PATCHED = False
            mod.patch(FakeApi)
            with tempfile.TemporaryDirectory(prefix="tree-e2e-") as td:
                p = str(Path(td) / "t.db")
                conn = sqlite3.connect(p)
                conn.executescript(db.SCHEMA)
                for key, val in [("title_lang_pref", "cn"), ("blacklist_enabled", "1"),
                                 ("video_blacklist", "里番, ipx")]:
                    conn.execute("INSERT INTO settings(key,value,updated_at) VALUES (?,?,?)", (key, val, FROZEN_NOW))
                for mid, fn, guess, cn in [(1, "Frieren.S01E01.mkv", "Frieren", "葬送的芙莉莲"),
                                           (2, "Frieren.S01E02.mkv", "Frieren", "葬送的芙莉莲")]:
                    conn.execute("INSERT INTO media_files(id,filename,title_guess,title_cn,size,path) VALUES (?,?,?,?,?,?)",
                                 (mid, fn, guess, cn, 1000, f"/media/s/{fn}"))
                conn.commit()
                conn.close()
                with mock.patch.object(config, "DB_PATH", p), mock.patch.object(db, "write_count", lambda: 0), \
                     mock.patch.object(api_mod, "_view_fingerprint", lambda: "fp"), \
                     mock.patch.object(api_mod, "_view_cache_get", lambda *a: None), \
                     mock.patch.object(api_mod, "_view_cache_put", lambda *a: None):
                    db._INITIALIZED = False
                    db._WAL_READY = None
                    a = FakeApi.__new__(FakeApi)
                    for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"}]:
                        api_mod._MEDIA_CACHE.clear()
                        blacklist._CLAUSE_CACHE.clear()
                        py = orig(a, options)
                        api_mod._MEDIA_CACHE.clear()
                        blacklist._CLAUSE_CACHE.clear()
                        rs = a.get_media_tree(options)
                        self.assertEqual(_norm(py), _norm(rs), f"options={options}")
