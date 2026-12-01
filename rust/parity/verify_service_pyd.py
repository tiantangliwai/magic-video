"""magic-service .pyd 验证：app.magic_service 扩展 vs Python app.api 只读方法。

重建与 run_service_parity 相同的隔离库 + 冻结 now + 注入 state，
直接调 .pyd 的 5 个函数逐条比对，验证 PyO3 绑定层无损。
全程 db_guard 守卫，不碰真实库、不联网。
"""
from __future__ import annotations

import datetime as dt
import json
import sqlite3
import sys
import tempfile
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import api as api_mod  # noqa: E402
from app import blacklist, config, db, magic_service as rs  # noqa: E402

PYD = ROOT / "app" / "magic_service.pyd"
if not PYD.exists():
    raise SystemExit(f".pyd 不存在，先编译：{PYD}")

FROZEN_NOW = "2026-11-30 14:35:10"
FROZEN_DT = dt.datetime(2026, 11, 30, 14, 35, 10)

mismatch = []
count = 0


def check(label, py, rust):
    global count
    count += 1
    try:
        py_n = json.loads(json.dumps(py, ensure_ascii=False, default=str))
        rs_n = json.loads(json.dumps(rust, ensure_ascii=False, default=str))
    except Exception:
        py_n, rs_n = py, rust
    if py_n != rs_n:
        mismatch.append((label, py_n, rs_n))


td = tempfile.TemporaryDirectory(prefix="magic-service-pyd-")
DB = str(Path(td.name) / "test.db")
conn = sqlite3.connect(DB)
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
    (5, "e.mkv", "no title cn", "", 1, 1, 600),
    (6, "f.mkv", "版本A", "版本A", 1, 7, 500),
    (7, "g.mkv", "版本B", "版本B", 1, 7, 400),
]
for mid, fn, guess, cn, season, ep, size in media:
    conn.execute(
        "INSERT INTO media_files(id,filename,title_guess,title_cn,season_no,episode_no,size,path) "
        "VALUES (?,?,?,?,?,?,?,?)",
        (mid, fn, guess, cn, season, ep, size, f"/media/{fn}"),
    )
for fid, pos, comp, pct in [(1, 300000, 0, 20), (2, 900000, 1, 100), (3, 100000, 0, 10), (6, 0, 0, 0)]:
    conn.execute(
        "INSERT INTO watch_progress(file_id,position_ms,completed,percent,last_played_at) VALUES (?,?,?,?,?)",
        (fid, pos, comp, pct, FROZEN_NOW),
    )
sessions = [
    (1, 1, "2026-11-30 10:00:00", 300000, 0, 300000, 300000),
    (2, 2, "2026-11-29 09:00:00", 600000, 0, 600000, 600000),
    (3, 3, "2026-11-28 08:00:00", 0, 0, 180000, 180000),
    (4, 4, "2026-11-27 07:00:00", 120000, 0, 120000, 600000),
    (5, 5, "2026-11-26 06:00:00", 0, 0, 30000, 30000),
    (6, 1, "2026-11-25 05:00:00", 5000, 0, 5000, 5000),
    (7, 6, "2026-11-24 04:00:00", 45000, 45000, 90000, 90000),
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
for did, path in [(1, "/media"), (2, "/archive")]:
    conn.execute(
        "INSERT INTO directories(id,path,enabled,file_count,created_at) VALUES (?,?,?,?,?)",
        (did, path, 1, 0, FROZEN_NOW),
    )
for raw, status, exp in [
    ("old", "hit", "2026-11-01 00:00:00"),
    ("fresh", "miss", "2026-12-01 00:00:00"),
    ("forever", "hit", None),
    ("err", "error", "2026-11-10 00:00:00"),
]:
    conn.execute(
        "INSERT INTO scrape_cache(raw_title,status,expires_at,created_at) VALUES (?,?,?,?)",
        (raw, status, exp, FROZEN_NOW),
    )
conn.commit()
conn.close()

with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(db, "write_count", lambda: 0):
    blacklist._STATE["version"] = None
    blacklist._CLAUSE_CACHE.clear()
    raw = blacklist._state()
state = {
    "keywords": raw["keywords"], "norm": raw["norm"],
    "paths": raw["paths"], "enabled": raw["enabled"],
}

api = api_mod.Api.__new__(api_mod.Api)


class FrozenDateTime(dt.datetime):
    @classmethod
    def now(cls, tz=None):
        return FROZEN_DT


with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(api_mod, "datetime", FrozenDateTime):
    for fid in [1, 6, 999]:
        check(f"get_versions({fid})", api.get_versions(fid), rs.get_versions(DB, fid))
    check("get_stats()", api.get_stats(), rs.get_stats(DB, state))
    for limit in [100, 2]:
        blacklist._CLAUSE_CACHE.clear()
        check(f"get_history({limit})", api.get_history(limit), rs.get_history(DB, limit, "cn", state))
    for days in [30, 7, 0]:
        blacklist._CLAUSE_CACHE.clear()
        check(f"get_watch_stats({days})", api.get_watch_stats(days), rs.get_watch_stats(DB, days, "cn", state, FROZEN_NOW))
    for month in ["2026-11", "bad"]:
        blacklist._CLAUSE_CACHE.clear()
        check(f"get_watch_calendar({month!r})", api.get_watch_calendar(month),
              rs.get_watch_calendar(DB, month, "cn", state, FROZEN_NOW))
    for keys in [[], ["葬送的芙莉莲"], ["葬送的芙莉莲", "不存在"]]:
        check(f"get_work_meta({keys})", api.get_work_meta(keys), rs.get_work_meta(DB, keys))
    for limit in [200, 0]:
        blacklist._CLAUSE_CACHE.clear()
        check(f"get_episode_review({limit})", api.get_episode_review(limit),
              rs.get_episode_review(DB, limit, "cn", state))
    for limit, keyword in [(500, ""), (1, ""), (500, "芙莉莲"), (0, "")]:
        blacklist._CLAUSE_CACHE.clear()
        check(f"get_watched_list({limit},{keyword!r})", api.get_watched_list(limit, keyword),
              rs.get_watched_list(DB, limit, keyword, state))

for keyword, limit in [("", 300), ("芙莉莲", 300), ("mkv", 2)]:
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_media_files(keyword, limit)
    check(f"get_media_files({keyword!r},{limit})", py, rs.get_media_files(DB, keyword, limit, "cn", state))

# get_completed / get_continue_watching_rows：下沉到 Rust 的主体 SQL + blacklist 过滤部分。
def _cw_py_rows(sql, params):
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        expr = api_mod._display_title_expr()
        rows = db.rows(sql.format(expr=expr), tuple(params))
        return blacklist.filter_rows(rows, keys=("display_title", "filename", "title_guess"))

COMPLETED_SQL = (
    "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, {expr} AS display_title, "
    "f.season_no, f.episode_no FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
    "WHERE p.completed = 1 ORDER BY p.last_played_at DESC LIMIT ?"
)
CONTINUE_SQL = (
    "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, {expr} AS display_title, "
    "f.season_no, f.episode_no FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
    "WHERE p.completed = 0 AND p.position_ms > 0 AND p.dismissed_at IS NULL "
    "ORDER BY p.last_played_at DESC LIMIT ?"
)
for limit in [50, 1, 0]:
    check(f"get_completed({limit})", _cw_py_rows(COMPLETED_SQL, (int(limit),)),
          rs.get_completed(DB, limit, "cn", state))
for size in [50, 1, 0]:
    check(f"get_continue_watching_rows({size})", _cw_py_rows(CONTINUE_SQL, (size,)),
          rs.get_continue_watching_rows(DB, size, "cn", state))

# media_files_page_rows：下沉部分对照（与 run_service_parity.py 同法）
def _page_py(options, page, size):
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        opt = options or {}
        where, params = api_mod.Api._media_filters(opt)
        ban_sql, ban_params = blacklist.sql_clause("f")
        sql_all = "SELECT COUNT(*) FROM media_files f" + (f" WHERE {ban_sql}" if ban_sql else "")
        total_all = int(db.scalar(sql_all, tuple(ban_params)) or 0)
        total_before = int(db.scalar(
            "SELECT COUNT(*) FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id WHERE " + where,
            tuple(params),
        ) or 0)
        order = api_mod._MEDIA_SORTS.get(
            str(opt.get("sort") or "newest").strip().lower(), api_mod._MEDIA_SORTS["newest"])
        sql = (
            f"SELECT f.*, {api_mod._display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            f"WHERE {where} ORDER BY {order}"
        )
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
        return {"rows": kept, "total": total, "total_all": total_all,
                "page": page, "page_size": size, "pages": pages, "from": first, "to": last}

for options, page, size in [
    ({}, 1, 200), ({"keyword": "芙莉莲"}, 1, 200), ({"match_state": "progress"}, 1, 200),
    ({"sort": "name"}, 1, 200), ({}, 2, 2), ({}, 1, 0),
]:
    py = _page_py(options, page, size)
    check(f"media_files_page_rows({options},{page},{size})", py,
          rs.media_files_page_rows(DB, options, "cn", state, page, size, None))

# media_tree_rows：下沉部分对照
def _tree_py(options):
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        opt = options or {}
        where, params = api_mod.Api._media_filters(opt)
        rows = db.rows(
            "SELECT f.id, f.dir_id, f.path, f.filename, f.size, f.title_raw, "
            "f.title_guess, f.title_cn, f.match_by, f.season_no, f.episode_no, f.year, "
            f"f.status, f.deleted_at, {api_mod._display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE " + where + " ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC",
            tuple(params),
        )
        return blacklist.filter_rows(rows)

for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"}, {"sort": "name"}]:
    check(f"media_tree_rows({options})", _tree_py(options),
          rs.media_tree_rows(DB, options, "cn", state, None))

# media_wall_rows：下沉部分对照
def _wall_py(options):
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        opt = options or {}
        where, params = api_mod.Api._media_filters(opt)
        rows = db.rows(
            "SELECT f.id, f.dir_id, f.path, f.filename, f.title_raw, f.title_guess, "
            "f.title_cn, f.match_by, f.season_no, f.episode_no, f.deleted_at, "
            f"{api_mod._display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE " + where + " ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC",
            tuple(params),
        )
        return blacklist.filter_rows(rows)

for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"}, {"source": "local"}]:
    check(f"media_wall_rows({options})", _wall_py(options),
          rs.media_wall_rows(DB, options, "cn", state, None))

from app import scanner, metadata
with mock.patch.object(config, "DB_PATH", DB):
    check("get_directories()", scanner.list_directories(), rs.get_directories(DB))
with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(db, "now", lambda: FROZEN_NOW):
    check("scrape_cache_stats()", metadata.scrape_cache_stats(), rs.scrape_cache_stats(DB, FROZEN_NOW))

td.cleanup()

print(f"magic-service .pyd 验证用例总数: {count}")
print(f"不一致数: {len(mismatch)}")
for label, py, rs_val in mismatch[:20]:
    print("---")
    print("CASE:", label)
    print("PY :", json.dumps(py, ensure_ascii=False, default=str)[:1000])
    print("RS :", json.dumps(rs_val, ensure_ascii=False, default=str)[:1000])
if mismatch:
    sys.exit(1)
print("ALL_OK")
