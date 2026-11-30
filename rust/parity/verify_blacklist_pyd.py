"""magic-blacklist .pyd 验证：app.magic_blacklist 扩展 vs Python app.blacklist。

复用 run_blacklist_parity 里的离线 patch 机制，直接对 pyd 函数逐条比对。
"""
from __future__ import annotations

import sys
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import blacklist, config, db, magic_blacklist as rs  # noqa: E402

PARITY_DB = "parity-blacklist-pyd.db"
SETTINGS: dict[str, str] = {}
_patches = [
    mock.patch.object(config, "DB_PATH", PARITY_DB),
    mock.patch.object(db, "write_count", return_value=0),
    mock.patch.object(db, "get_setting", side_effect=lambda k, *a, **kw: SETTINGS.get(k, "")),
]
for _p in _patches:
    _p.start()

mismatch = []
count = 0


def check(label, py, rust):
    global count
    count += 1
    if py != rust:
        mismatch.append((label, py, rust))


def mk_state(keywords, paths, enabled):
    SETTINGS.clear()
    SETTINGS.update({
        "video_blacklist": ",".join(keywords),
        "video_blacklist_paths": ",".join(paths),
        "blacklist_enabled": "1" if enabled else "0",
    })
    blacklist.invalidate()
    snap = {
        "keywords": list(blacklist.keywords()),
        "norm": list(blacklist.norm_keywords()),
        "paths": list(blacklist.path_keywords()),
        "enabled": bool(blacklist.enabled()),
    }
    return snap, rs.build_state(",".join(keywords), ",".join(paths), "1" if enabled else "0")


# 归一化
for s in ["", "Re：Zero", "ＦＣ２ＰＰＶ", "FC2-PPV-1288053", "三上悠亜", "三上悠亞",
          "BDrip X264", "mvsd.naiad", "  ＡＢＣ  ", "・middle・"]:
    check(f"normalize_name({s})", blacklist.normalize_name(s), rs.normalize_name(s))
for s in [r"D:\片库\里番", r"D:\片库\\里番\01.mkv", "D:/TEMP/", "  D:/UPPER/  "]:
    check(f"normalize_path({s})", blacklist.normalize_path(s), rs.normalize_path(s))

# state 构建
for kws, paths, enabled in [
    (["三上悠亚", "fc2ppv"], [], True),
    (["ipx", "ure", "fc2ppv"], [r"D:\片库\里番"], True),
    (["a", "b", "c"], [], False),
    (["古明地恋", "東方"], ["E:/x/y"], True),
]:
    py_snap, rust_state = mk_state(kws, paths, enabled)
    check(f"state.keywords {kws}", py_snap["keywords"], rust_state["keywords"])
    check(f"state.norm {kws}", py_snap["norm"], rust_state["norm"])
    check(f"state.paths {paths}", py_snap["paths"], rust_state["paths"])
    check(f"state.enabled {kws}", py_snap["enabled"], rust_state["enabled"])
    check(f"status {kws}", blacklist.status(), dict(rs.status(rust_state)))

# 判定：用注入 state 对照
W_STATE, R_STATE = mk_state(["ipx", "ure", "fc2ppv"], [r"D:\片库\里番"], True)
blacklist._STATE.update(version=(PARITY_DB, 0), keywords=W_STATE["keywords"],
                        norm=W_STATE["norm"], paths=W_STATE["paths"], enabled=True)
blacklist._CLAUSE_CACHE.clear()

for t in ["FC2-PPV-1288053", "BDrip X264", "future", "return", "tsurezure",
          "IPX-001", "ipx001", "PRED733", "mvsd.naiad", "普通番剧名", "", "ure", "abcuredef"]:
    check(f"match_text({t})", blacklist._match_text(t), rs.match_text(t, R_STATE))

for names in [["普通番"], ["FC2-PPV-1", "普通"], ["x", "ipx-2"]]:
    check(f"hit({names})", blacklist.hit(*names), rs.hit(list(names), R_STATE))

for p in [r"D:\片库\里番\01.mkv", r"D:\片库\里番2\01.mkv", r"D:\片库\正常\01.mkv",
          r"d:/片库/里番/01.mkv", r"E:/x/y/z.mkv"]:
    check(f"path_hit({p})", blacklist.path_hit(p), rs.path_hit(p, R_STATE))

# sql_clause
blacklist._CLAUSE_CACHE.clear()
py_sql, py_params = blacklist.sql_clause("f")
rs_sql, rs_params = rs.sql_clause("f", R_STATE)
check("sql_clause.sql", py_sql, rs_sql)
check("sql_clause.params", py_params, rs_params)

# filter_rows
ROWS = [
    {"filename": "FC2-PPV-1288053.mkv", "title_cn": "", "path": r"D:\片库\正常\a.mkv"},
    {"filename": "普通番.mkv", "title_cn": "葬送的芙莉莲", "path": r"D:\片库\正常\b.mkv"},
    {"filename": "s01e01.mkv", "display_title": "普通番", "path": r"D:\片库\里番\d.mkv"},
]
check("filter_rows", blacklist.filter_rows(ROWS),
      rs.filter_rows(ROWS, list(blacklist._ROW_KEYS), R_STATE))

for _p in reversed(_patches):
    _p.stop()

print(f"magic-blacklist .pyd 验证用例总数: {count}")
print(f"不一致数: {len(mismatch)}")
for label, py, rust in mismatch[:15]:
    print(f"  {label}: PY={py!r} RS={rust!r}")
if mismatch:
    sys.exit(1)
print("ALL_OK")
