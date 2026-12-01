"""magic-watchlist .pyd 验证：app.magic_watchlist 扩展 vs Python app.watchlist。

DB 操作在隔离临时库上对照；全程 db_guard 守卫。
"""
from __future__ import annotations

import sys
import tempfile
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import config, db, magic_watchlist as rs, watchlist  # noqa: E402

MISMATCH = []
COUNT = 0


def check(label, py, rust):
    global COUNT
    COUNT += 1
    if py != rust:
        MISMATCH.append((label, py, rust))


# 纯逻辑
for text in ["已下载：\n葬送的芙莉莲\n\n未下载：\n致命的顺从\n", "", "未下载：\nA\nA\n"]:
    py = watchlist.parse_sections(text)
    ru = [{"title": x["title"], "downloaded": x["downloaded"]} for x in rs.parse_sections(text)]
    check(f"parse_sections({text[:16]!r})", py, ru)
    check(f"preview({text[:16]!r})", watchlist.preview(text), dict(rs.preview(text)))

for line in ["  1. 标题  ", "【番剧】Re：Zero", "ＡＢＣ", ""]:
    check(f"clean_line({line!r})", watchlist.clean_line(line), rs.clean_line(line))

DEFAULTS = {str(k): v for k, v in config.DEFAULTS.items()}


def make_db(p: Path, seed=True):
    with mock.patch.object(config, "DB_PATH", p):
        db._INITIALIZED = False
        db._WAL_READY = None
        db.init_db()
        if seed:
            now = db.now()
            for title, dl, order in [("葬送的芙莉莲", 1, 1), ("致命的顺从", 0, 2), ("棺姬嘉依卡", 0, 3)]:
                db.execute(
                    "INSERT INTO watchlist(title,downloaded,sort_order,source,created_at,updated_at) VALUES (?,?,?,'manual',?,?)",
                    (title, dl, order, now, now),
                )


with tempfile.TemporaryDirectory(prefix="wl-pyd-") as td:
    tmp = Path(td)
    seed_py = tmp / "py.db"
    seed_rs = tmp / "rs.db"
    make_db(seed_py)
    make_db(seed_rs)

    # add（Python 作用于 seed_py，Rust 作用于 seed_rs，各自独立库）
    with mock.patch.object(config, "DB_PATH", seed_py):
        db._INITIALIZED = False
        py = watchlist.add("新番", False)
    ru = rs.add(str(seed_rs), "新番", False, DEFAULTS)
    check("add.result", py, ru)

    # set_downloaded
    with mock.patch.object(config, "DB_PATH", seed_py):
        py = watchlist.set_downloaded(2, True)
    ru = rs.set_downloaded(str(seed_rs), 2, True)
    check("set_downloaded", py, ru)

    # rename / move_top
    with mock.patch.object(config, "DB_PATH", seed_py):
        py = watchlist.rename(1, "  新标题  ")
    check("rename", py, rs.rename(str(seed_rs), 1, "  新标题  "))
    with mock.patch.object(config, "DB_PATH", seed_py):
        py = watchlist.move_top(3)
    check("move_top", py, rs.move_top(str(seed_rs), 3))

    # import_text
    imp = "已下载：\n福星小子\n\n未下载：\n进击的巨人\n"
    with mock.patch.object(config, "DB_PATH", seed_py):
        py = watchlist.import_text(imp, False)
    check("import_text", py, rs.import_text(str(seed_rs), imp, False, DEFAULTS))

    # 用有 media 数据的库
    with mock.patch.object(config, "DB_PATH", seed_py):
        db._INITIALIZED = False
        db.execute("INSERT INTO media_files(path,filename,size,title_guess,title_cn,season_no,episode_no) VALUES (?,?,?,?,?,?,?)",
                   ("D:/Anime/Frieren/Frieren.S01E01.mkv", "Frieren.S01E01.mkv", 1000, "Frieren", "葬送的芙莉莲", 1, 1))
        media = watchlist.media_index()
    mj = [
        {"id": r["id"], "filename": r.get("filename", ""), "path": r.get("path", ""),
         "title_raw": r.get("title_raw") or "", "title_guess": r.get("title_guess") or "",
         "title_cn": r.get("title_cn") or "", "season_no": r.get("season_no"),
         "episode_no": r.get("episode_no"), "display_title": r.get("display_title") or "",
         "completed": r.get("completed", 0), "title_hay": r["_title_hay"],
         "full_hay": r["_full_hay"], "tokens": sorted(r["_tokens"])}
        for r in media
    ]
    for title in ["葬送的芙莉莲", "不存在的作品"]:
        c, files, kw = watchlist.match_files(title, media)
        ru = rs.match_files(title, mj)
        check(f"match_files({title})", {"count": c, "shown": files, "keyword": kw}, dict(ru))

    # items：watchlist 全量 + 本地匹配（两个独立库做相同 seed，忽略各自真实 now 时间戳）
    def _strip_ts(rows):
        return [{k: v for k, v in r.items() if k not in ("created_at", "updated_at")} for r in rows]

    with mock.patch.object(config, "DB_PATH", seed_py):
        py_items = watchlist.items("")
    rs_items = rs.items(str(seed_rs), "", mj, DEFAULTS)
    check("items.ok", py_items["ok"], rs_items["ok"])
    check("items.total", py_items["total"], rs_items["total"])
    check("items.downloaded", py_items["downloaded"], rs_items["downloaded"])
    check("items.pending", py_items["pending"], rs_items["pending"])
    check("items.matched", py_items["matched"], rs_items["matched"])
    check("items.rows", _strip_ts(py_items["items"]), _strip_ts(rs_items["items"]))
    # keyword 过滤分支
    with mock.patch.object(config, "DB_PATH", seed_py):
        py_kw = watchlist.items("芙莉莲")
    rs_kw = rs.items(str(seed_rs), "芙莉莲", mj, DEFAULTS)
    check("items(keyword).total", py_kw["total"], rs_kw["total"])
    check("items(keyword).rows", _strip_ts(py_kw["items"]), _strip_ts(rs_kw["items"]))

print(f"magic-watchlist .pyd 验证用例总数: {COUNT}")
print(f"不一致数: {len(MISMATCH)}")
for label, py, ru in MISMATCH[:15]:
    print(f"  {label}: PY={py!r} RS={ru!r}")
if MISMATCH:
    sys.exit(1)
print("ALL_OK")
