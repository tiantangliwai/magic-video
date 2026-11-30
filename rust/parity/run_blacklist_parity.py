"""magic-blacklist 跨语言对拍：Rust CLI vs Python app.blacklist。

全程只调纯函数，state 通过 monkeypatch _STATE 注入（不读库、不碰真实库）。
顶层装 db_guard 保险，并把 DB_PATH / write_count / get_setting 全部 patch 成离线值。
"""
from __future__ import annotations

import json
import subprocess
import sys
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import blacklist, config, db  # noqa: E402

# ---- 离线环境：让 _state() 永不连库 ----
PARITY_DB = "parity-blacklist.db"
SETTINGS: dict[str, str] = {}
_patches = [
    mock.patch.object(config, "DB_PATH", PARITY_DB),
    mock.patch.object(db, "write_count", return_value=0),
    mock.patch.object(db, "get_setting", side_effect=lambda k, *a, **kw: SETTINGS.get(k, "")),
]
for _p in _patches:
    _p.start()

CLI = ROOT / "rust" / "target" / "debug" / "blacklist_parity_cli.exe"
if not CLI.exists():
    raise SystemExit(f"CLI 不存在，先编译：{CLI}")


def force_state(keywords, paths, enabled):
    """注入 blacklist 的进程内 state 快照，version 与 _state() 计算值一致。"""
    norm = [blacklist.normalize_name(w) for w in keywords]
    blacklist._STATE.update(
        version=(PARITY_DB, 0),
        keywords=list(keywords),
        norm=norm,
        paths=list(paths),
        enabled=bool(enabled),
    )


CASES = []


def add(payload, expected_fn):
    CASES.append((payload, expected_fn))


# ---- 归一化（不依赖 state） ----
NAME_SAMPLES = [
    "", "Re：Zero", "ＦＣ２ＰＰＶ", "FC2-PPV-1288053", "三上悠亜", "三上悠亞",
    "三上悠亚", "BDrip X264", "mvsd.naiad", "SSIS_001", "ipx", "ＦＵＴＵＲＥ",
    "  ＡＢＣ  ", "・middle・", "仿真蛋白质", "混ざった应从",
]
for s in NAME_SAMPLES:
    add({"op": "normalize_name", "text": s}, lambda v=s: blacklist.normalize_name(v))

PATH_SAMPLES = [
    "", r"D:\片库\里番", r"D:\片库\\里番\01.mkv", "D:/TEMP/",
    r"C:\Anime\FC2-PPV", "  D:/UPPER/  ", r"\\server\share\dir",
]
for s in PATH_SAMPLES:
    add({"op": "normalize_path", "text": s}, lambda v=s: blacklist.normalize_path(v))

# ---- state 构建：用 Python 真实 _state() 读离线 SETTINGS ----
STATE_SPECS = [
    ("三上悠亚,FC2PPV", "", "1"),
    ("ipx,ure,fc2ppv", r"D:\片库\里番", "1"),
    ("", r"D:\片库\里番", "1"),
    ("a,b,c", "", "0"),
    ("a,b,c", "", "false"),
    ("a,b,c", "", ""),
    ("古明地恋,東方", "E:/x/y", "on"),
    ("ＡＢＣ,abc,ＡＢＣ", "", "1"),
]
state_snapshots = []
for raw_words, raw_paths, flag in STATE_SPECS:
    SETTINGS.clear()
    SETTINGS.update({
        "video_blacklist": raw_words,
        "video_blacklist_paths": raw_paths,
        "blacklist_enabled": flag,
    })
    blacklist.invalidate()  # version -> None，强制从离线 SETTINGS 重建
    snapshot = {
        "keywords": list(blacklist.keywords()),
        "norm": list(blacklist.norm_keywords()),
        "paths": list(blacklist.path_keywords()),
        "enabled": bool(blacklist.enabled()),
    }
    state_snapshots.append(snapshot)
    add({"op": "build_state", "raw_words": raw_words, "raw_paths": raw_paths,
         "enabled_flag": flag}, lambda s=snapshot: s)
    add({"op": "active", "state": snapshot},
        lambda s=snapshot: (s["enabled"] and bool(s["keywords"] or s["paths"])))
    add({"op": "status", "state": snapshot}, lambda s=snapshot: {
        "enabled": s["enabled"], "count": len(s["keywords"]),
        "keywords": s["keywords"], "paths": s["paths"],
        "path_count": len(s["paths"]),
    })
    add({"op": "sql_clause", "alias": "f", "state": snapshot},
        lambda s=snapshot: _py_sql_clause(s, "f"))


def inject(snapshot):
    force_state(snapshot["keywords"], snapshot["paths"], snapshot["enabled"])
    blacklist._CLAUSE_CACHE.clear()  # version 相同，必须手动清缓存避免命中旧结果


def _py_sql_clause(snapshot, alias):
    inject(snapshot)
    sql, params = blacklist.sql_clause(alias)
    return {"sql": sql, "params": params}


# ---- match_text / hit / path_hit ----
MAIN_STATE = state_snapshots[1]

TEXT_SAMPLES = [
    "FC2-PPV-1288053", "BDrip X264", "future", "return", "tsurezure",
    "IPX-001", "ipx001", "PRED733", "mvsd.naiad", "SSIS_001", "普通番剧名",
    "三上悠亜 作品", "ＦＣ２ＰＰＶ-123", "", "ure", "abcuredef", "ipx-abc",
]
for t in TEXT_SAMPLES:
    add({"op": "match_text", "text": t, "state": MAIN_STATE},
        lambda v=t, s=MAIN_STATE: _py_match(v, s))


def _py_match(text, snapshot):
    inject(snapshot)
    return blacklist._match_text(text)


for names in [["普通番"], ["FC2-PPV-1", "普通"], ["x", "ipx-2"], ["", ""]]:
    add({"op": "hit", "names": names, "state": MAIN_STATE},
        lambda n=names, s=MAIN_STATE: _py_hit(n, s))


def _py_hit(names, snapshot):
    inject(snapshot)
    return blacklist.hit(*names)


for p in [r"D:\片库\里番\01.mkv", r"D:\片库\里番2\01.mkv", r"D:\片库\正常\01.mkv",
          r"d:/片库/里番/01.mkv", r"D:\other\里番\x.mkv", r"E:/x/y/z.mkv", ""]:
    add({"op": "path_hit", "path": p, "state": MAIN_STATE},
        lambda v=p, s=MAIN_STATE: _py_path_hit(v, s))


def _py_path_hit(path, snapshot):
    inject(snapshot)
    return blacklist.path_hit(path)


# ---- filter_rows ----
ROWS = [
    {"filename": "FC2-PPV-1288053.mkv", "title_cn": "", "path": r"D:\片库\正常\a.mkv"},
    {"filename": "普通番.mkv", "title_cn": "葬送的芙莉莲", "path": r"D:\片库\正常\b.mkv"},
    {"filename": "BDrip X264.mkv", "title_guess": "", "path": r"D:\片库\正常\c.mkv"},
    {"filename": "s01e01.mkv", "display_title": "普通番", "path": r"D:\片库\里番\d.mkv"},
    {"filename": "s01e02.mkv", "display_title": "里番2", "path": r"D:\片库\里番2\e.mkv"},
]
add({"op": "filter_rows", "rows": ROWS, "keys": list(blacklist._ROW_KEYS), "state": MAIN_STATE},
    lambda: _py_filter_rows(ROWS, MAIN_STATE))


def _py_filter_rows(rows, snapshot):
    inject(snapshot)
    return blacklist.filter_rows(rows)


# ---- 执行对拍 ----
proc = subprocess.Popen(
    [str(CLI)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    stderr=subprocess.PIPE, text=True, encoding="utf-8",
)
inputs = "\n".join(json.dumps(payload, ensure_ascii=False) for payload, _ in CASES) + "\n"
out, err = proc.communicate(inputs, timeout=120)
if proc.returncode != 0:
    raise SystemExit(f"CLI 退出码 {proc.returncode}: {err}")

lines = [line for line in out.splitlines() if line.strip()]
if len(lines) != len(CASES):
    raise SystemExit(f"结果条数不符：期望 {len(CASES)}，得到 {len(lines)}\nSTDERR: {err}")

mismatches = []
for (payload, expected_fn), line in zip(CASES, lines):
    try:
        rs = json.loads(line)
    except Exception as exc:
        mismatches.append((payload, f"JSON 解析失败: {exc}", line))
        continue
    try:
        py = expected_fn()
    except Exception as exc:
        mismatches.append((payload, f"Python 期望计算失败: {exc}", rs))
        continue
    try:
        py_norm = json.loads(json.dumps(py, ensure_ascii=False, default=str))
        rs_norm = json.loads(json.dumps(rs, ensure_ascii=False, default=str))
    except Exception:
        py_norm, rs_norm = py, rs
    if py_norm != rs_norm:
        mismatches.append((payload, py_norm, rs_norm))

for _p in reversed(_patches):
    _p.stop()

print(f"magic-blacklist parity 用例总数: {len(CASES)}")
print(f"不一致数: {len(mismatches)}")
for payload, py, rs in mismatches[:15]:
    print("---")
    print("CASE:", json.dumps(payload, ensure_ascii=False)[:300])
    print("PY :", json.dumps(py, ensure_ascii=False, default=str)[:400])
    print("RS :", json.dumps(rs, ensure_ascii=False, default=str)[:400])
if mismatches:
    sys.exit(1)
print("ALL_OK")
