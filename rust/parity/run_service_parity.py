"""magic-service 跨语言对拍：Rust CLI vs Python app.api 只读方法。

5 个方法（get_versions / get_stats / get_history / get_watch_stats /
get_watch_calendar）都是纯 DB 读 + 聚合，不依赖 Api 实例状态。
用单个隔离库 + db_guard 守卫；blacklist state 与 now 日期显式注入两通道，
保证 parity 冻结在同一份快照上。绝不碰真实库、不联网。
"""
from __future__ import annotations

import datetime as dt
import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import api as api_mod  # noqa: E402
from app import blacklist, config, db  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "service_parity_cli.exe"
if not CLI.exists():
    raise SystemExit(f"CLI 不存在，先编译：{CLI}")

# 冻结的"当前时间"：两通道共用，保证日期边界一致。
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


def run_cli(payload):
    proc = subprocess.run(
        [str(CLI)], input=json.dumps(payload, ensure_ascii=False) + "\n",
        capture_output=True, text=True, encoding="utf-8", timeout=60,
    )
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    if not lines:
        raise RuntimeError(f"CLI 无输出: {proc.stderr}")
    return json.loads(lines[0])


# ---------- 构造隔离库 ----------
td = tempfile.TemporaryDirectory(prefix="magic-service-parity-")
DB = str(Path(td.name) / "test.db")

conn = sqlite3.connect(DB)
conn.executescript(db.SCHEMA)
# settings：标题语言偏好 + 黑名单（含一个短英文词边界样本）
for key, val in [
    ("title_lang_pref", "cn"),
    ("blacklist_enabled", "1"),
    ("video_blacklist", "里番, ipx"),
    ("video_blacklist_paths", "/tmp/banned"),
]:
    conn.execute("INSERT INTO settings(key,value,updated_at) VALUES (?,?,?)", (key, val, FROZEN_NOW))
# media_files
media = [
    (1, "a.mkv", "葬送的芙莉莲", "葬送的芙莉莲", "", 1, 12, 1000, "", ""),
    (2, "b.mkv", "Fullmetal Alchemist", "钢之炼金术师", "", 1, 12, 900, "", ""),
    (3, "c.mkv", "BDrip X264", "BDrip X264", "", 2, 5, 800, "", ""),
    (4, "d.mkv", "里番 test", "里番 test", "", 1, 3, 700, "", ""),
    (5, "e.mkv", "no title cn", "", "", 1, 1, 600, "", ""),
    (6, "f.mkv", "版本A", "版本A", "", 1, 7, 500, "", ""),
    (7, "g.mkv", "版本B", "版本B", "", 1, 7, 400, "", ""),
]
for r in media:
    conn.execute(
        "INSERT INTO media_files(id,filename,title_guess,title_cn,custom_title,season_no,episode_no,size,deleted_at,path) "
        "VALUES (?,?,?,?,?,?,?,?,?,?)",
        (r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8], f"/media/{r[1]}"),
    )
# watch_progress
for fid, pos, comp, pct in [(1, 300000, 0, 20), (2, 900000, 1, 100), (3, 100000, 0, 10), (6, 0, 0, 0)]:
    conn.execute(
        "INSERT INTO watch_progress(file_id,position_ms,completed,percent,last_played_at) VALUES (?,?,?,?,?)",
        (fid, pos, comp, pct, FROZEN_NOW),
    )
# watch_sessions（含精确时长与旧会话估算样本）
sessions = [
    (1, 1, "2026-11-30 10:00:00", 300000, 0, 300000, 300000),
    (2, 2, "2026-11-29 09:00:00", 600000, 0, 600000, 600000),
    (3, 3, "2026-11-28 08:00:00", 0, 0, 180000, 180000),   # watched_ms=0，区间估算 180s
    (4, 4, "2026-11-27 07:00:00", 120000, 0, 120000, 600000),  # 黑名单标题，应被滤
    (5, 5, "2026-11-26 06:00:00", 0, 0, 30000, 30000),     # 区间<60s，估 0
    (6, 1, "2026-11-25 05:00:00", 5000, 0, 5000, 5000),    # 同作品更旧会话，get_history 应去重掉
    (7, 6, "2026-11-24 04:00:00", 45000, 45000, 90000, 90000),  # 拖动异常样本
]
for sid, fid, started, watched, frm, to, mx in sessions:
    conn.execute(
        "INSERT INTO watch_sessions(id,file_id,started_at,watched_ms,from_ms,to_ms,max_ms) VALUES (?,?,?,?,?,?,?)",
        (sid, fid, started, watched, frm, to, mx),
    )
# watched_list
for tid, title in [(1, "葬送的芙莉莲"), (2, "钢之炼金术师")]:
    conn.execute(
        "INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source,status,imported_at) "
        "VALUES (?,?,?,?,?,?,?,?,?)",
        (tid, title, title, 1, 1, 12, "manual", "watched", FROZEN_NOW),
    )
# 集数待确认：低置信度文件（含一个黑名单命中项）
conn.execute(
    "UPDATE media_files SET episode_confidence='low', episode_source='bracket' WHERE id IN (3,4)"
)
# 作品标注
conn.execute(
    "INSERT INTO work_meta(work_key, rating, tags, updated_at) VALUES (?,?,?,?)",
    ("葬送的芙莉莲", 9, "治愈,奇幻", FROZEN_NOW),
)
# directories
for did, path in [(1, "/media"), (2, "/archive")]:
    conn.execute(
        "INSERT INTO directories(id,path,enabled,file_count,created_at) VALUES (?,?,?,?,?)",
        (did, path, 1, 0, FROZEN_NOW),
    )
# scrape_cache：1 个过期、1 个未过期、1 个永不过期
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

# 让 Python 侧读到隔离库；清 blacklist 缓存强制重算 state。
with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(db, "write_count", lambda: 0):
    blacklist._STATE["version"] = None
    blacklist._CLAUSE_CACHE.clear()
    state_raw = blacklist._state()
state = {
    "keywords": state_raw["keywords"],
    "norm": state_raw["norm"],
    "paths": state_raw["paths"],
    "enabled": state_raw["enabled"],
}

api = api_mod.Api.__new__(api_mod.Api)  # 绕过 __init__，这些纯读方法不用实例状态

COMMON = {"db_path": DB, "state": state, "pref": "cn", "now": FROZEN_NOW}

# ---------- 对拍 ----------

# get_versions
for fid in [1, 6, 999]:
    with mock.patch.object(config, "DB_PATH", DB):
        py = api.get_versions(fid)
    rs = run_cli({**COMMON, "op": "get_versions", "file_id": fid})
    check(f"get_versions({fid})", py, rs)

# get_stats
with mock.patch.object(config, "DB_PATH", DB):
    py = api.get_stats()
rs = run_cli({**COMMON, "op": "get_stats"})
check("get_stats()", py, rs)

# get_history（limit）
for limit in [100, 2, 1000]:
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_history(limit)
    rs = run_cli({**COMMON, "op": "get_history", "limit": limit})
    check(f"get_history({limit})", py, rs)

# get_watch_stats（冻结 datetime）
class FrozenDateTime(dt.datetime):
    @classmethod
    def now(cls, tz=None):
        return FROZEN_DT

for days in [30, 7, 365, 0]:
    with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(api_mod, "datetime", FrozenDateTime):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_watch_stats(days)
    rs = run_cli({**COMMON, "op": "get_watch_stats", "days": days})
    check(f"get_watch_stats({days})", py, rs)

# get_watch_calendar
for month in ["2026-11", "2026-10", "bad", ""]:
    with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(api_mod, "datetime", FrozenDateTime):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_watch_calendar(month)
    rs = run_cli({**COMMON, "op": "get_watch_calendar", "month": month})
    check(f"get_watch_calendar({month!r})", py, rs)

# get_work_meta
for keys in [[], ["葬送的芙莉莲"], ["葬送的芙莉莲", "不存在", "钢之炼金术师"]]:
    with mock.patch.object(config, "DB_PATH", DB):
        py = api.get_work_meta(keys)
    rs = run_cli({**COMMON, "op": "get_work_meta", "work_keys": keys})
    check(f"get_work_meta({keys})", py, rs)

# get_episode_review（limit 含 0→200 的 falsy 边界）
for limit in [200, 1, 0]:
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_episode_review(limit)
    rs = run_cli({**COMMON, "op": "get_episode_review", "limit": limit})
    check(f"get_episode_review({limit})", py, rs)

# get_watched_list（keyword LIKE 转义 + size<=0 全部）
for limit, keyword in [(500, ""), (1, ""), (500, "芙莉莲"), (500, "%"), (500, "不存在"), (0, "")]:
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_watched_list(limit, keyword)
    rs = run_cli({**COMMON, "op": "get_watched_list", "limit": limit, "keyword": keyword})
    check(f"get_watched_list({limit},{keyword!r})", py, rs)

# get_media_files（平铺列表，SQL 粗筛 + display_title）
for keyword, limit in [("", 300), ("芙莉莲", 300), ("mkv", 2), ("BDrip", 300)]:
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        py = api.get_media_files(keyword, limit)
    rs = run_cli({**COMMON, "op": "get_media_files", "keyword": keyword, "limit": limit})
    check(f"get_media_files({keyword!r},{limit})", py, rs)

# get_completed / get_continue_watching_rows：只对比下沉到 Rust 的「主体 SQL + blacklist 过滤」部分。
# 树依赖 helper（_attach_work_titles / _completed_followups）留 Python，不在此对拍。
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
for limit in [50, 1, 0, -1]:
    py = _cw_py_rows(COMPLETED_SQL, (int(limit),))
    rs = run_cli({**COMMON, "op": "get_completed", "limit": limit})
    check(f"get_completed({limit})", py, rs)
for size in [50, 1, 2, 0]:
    py = _cw_py_rows(CONTINUE_SQL, (size,))
    rs = run_cli({**COMMON, "op": "get_continue_watching_rows", "size": size})
    check(f"get_continue_watching_rows({size})", py, rs)

# media_files_page_rows：下沉部分（_media_filters + 主体 SELECT + blacklist 过滤 + 分页元数据）。
# 缓存 / _attach_versions / 树 / 封面解析留 Python；封面筛选通过 covered_ids 注入，此处测 None 分支。
def _page_py(options, page, size):
    with mock.patch.object(config, "DB_PATH", DB):
        blacklist._CLAUSE_CACHE.clear()
        opt = options or {}
        where, params = api_mod.Api._media_filters(opt)
        # total_all：只按黑名单口径（复刻 get_media_files_page 1410-1413）
        ban_sql, ban_params = blacklist.sql_clause("f")
        sql_all = "SELECT COUNT(*) FROM media_files f" + (f" WHERE {ban_sql}" if ban_sql else "")
        total_all = int(db.scalar(sql_all, tuple(ban_params)) or 0)
        # total（过滤前）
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
    ({}, 1, 200), ({"keyword": "芙莉莲"}, 1, 200), ({"keyword": "mkv"}, 1, 2),
    ({"match_state": "matched"}, 1, 200), ({"match_state": "unmatched"}, 1, 200),
    ({"match_state": "progress"}, 1, 200), ({"sort": "name"}, 1, 200),
    ({"sort": "cn"}, 1, 3), ({"sort": "progress"}, 1, 200), ({"sort": "size"}, 1, 200),
    ({"directory_id": 1}, 1, 200), ({"keyword": "%"}, 1, 200),
    ({}, 2, 2), ({}, 1, 0), ({"keyword": "_"}, 1, 200),
]:
    py = _page_py(options, page, size)
    rs = run_cli({**COMMON, "op": "media_files_page_rows", "options": options,
                  "page": page, "size": size})
    check(f"media_files_page_rows({options},{page},{size})", py, rs)

# media_tree_rows：下沉部分（_media_filters + 固定 SELECT + blacklist），树构建留 Python。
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

for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"},
                {"match_state": "unmatched"}, {"sort": "name", "keyword": "mkv"},
                {"directory_id": 1}, {"keyword": "%"}]:
    py = _tree_py(options)
    rs = run_cli({**COMMON, "op": "media_tree_rows", "options": options})
    check(f"media_tree_rows({options})", py, rs)

# media_wall_rows：下沉部分（_media_filters + 固定列集 SELECT + blacklist），树/封面留 Python。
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

for options in [{}, {"keyword": "芙莉莲"}, {"match_state": "matched"},
                {"source": "local"}, {"sort": "name", "keyword": "mkv"}]:
    py = _wall_py(options)
    rs = run_cli({**COMMON, "op": "media_wall_rows", "options": options})
    check(f"media_wall_rows({options})", py, rs)

# get_directories（走 scanner.list_directories → db.rows）
from app import scanner
with mock.patch.object(config, "DB_PATH", DB):
    py = scanner.list_directories()
rs = run_cli({**COMMON, "op": "get_directories"})
check("get_directories()", py, rs)

# scrape_cache_stats（patch db.now 冻结）
from app import metadata
with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(db, "now", lambda: FROZEN_NOW):
    py = metadata.scrape_cache_stats()
rs = run_cli({**COMMON, "op": "scrape_cache_stats"})
check("scrape_cache_stats()", py, rs)

# title_lang_pref=orig 分支：直接改隔离库的设置，Python 侧 _display_title_expr 会读到 orig，
# CLI 侧注入 pref=orig，两边走同一分支。
conn2 = sqlite3.connect(DB)
conn2.execute("UPDATE settings SET value='orig' WHERE key='title_lang_pref'")
conn2.commit()
conn2.close()
for op, extra, label in [
    ("get_history", {"limit": 100}, "get_history(orig)"),
    ("get_watch_stats", {"days": 30}, "get_watch_stats(orig)"),
    ("get_watch_calendar", {"month": "2026-11"}, "get_watch_calendar(orig)"),
]:
    with mock.patch.object(config, "DB_PATH", DB), mock.patch.object(api_mod, "datetime", FrozenDateTime):
        blacklist._CLAUSE_CACHE.clear()
        if op == "get_history":
            py = api.get_history(extra["limit"])
        elif op == "get_watch_stats":
            py = api.get_watch_stats(extra["days"])
        else:
            py = api.get_watch_calendar(extra["month"])
    rs = run_cli({**COMMON, "op": op, "pref": "orig", **extra})
    check(label, py, rs)

td.cleanup()

print(f"magic-service parity 用例总数: {count}")
print(f"不一致数: {len(mismatch)}")
for label, py, rs in mismatch[:20]:
    print("---")
    print("CASE:", label)
    print("PY :", json.dumps(py, ensure_ascii=False, default=str)[:1200])
    print("RS :", json.dumps(rs, ensure_ascii=False, default=str)[:1200])
if mismatch:
    sys.exit(1)
print("ALL_OK")
