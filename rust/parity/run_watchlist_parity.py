"""magic-watchlist 跨语言对拍：Rust CLI vs Python app.watchlist。

DB 操作用两个内容相同的隔离临时库（Python 库 / Rust 库），各自执行后比对
返回值 + watchlist 表快照。全程 db_guard 守卫，绝不碰真实库。
"""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import blacklist, config, db, watchlist  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "watchlist_parity_cli.exe"
if not CLI.exists():
    raise SystemExit(f"CLI 不存在，先编译：{CLI}")

DEFAULTS = {str(k): v for k, v in config.DEFAULTS.items()}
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


# ---- 纯逻辑对拍 ----
SECTION_TEXTS = [
    "已下载：\n葬送的芙莉莲\n葬送的芙莉莲\n\n未下载：\n致命的顺从\n棺姬嘉依卡\n",
    "未下载：\nRe：Zero\n  编号 1. 会长大人是女仆  \n",
    "随便一行\n已下载:\nA作品\n已下载：\nB作品\n",
    "", "已下载：\n", "未下载：\n\n\n",
]
for text in SECTION_TEXTS:
    check(f"parse_sections({text[:20]!r})", watchlist.parse_sections(text),
          run_cli({"op": "parse_sections", "text": text}))
    check(f"preview({text[:20]!r})", watchlist.preview(text),
          run_cli({"op": "preview", "text": text}))

for line in ["  1. 标题  ", "【番剧】Re：Zero", "ＡＢＣ", "", "  「测试」  "]:
    check(f"clean_line({line!r})", watchlist.clean_line(line),
          run_cli({"op": "clean_line", "text": line}))


# ---- DB 操作对拍（隔离库，Python 与 Rust 各操作一份相同初始库） ----
def make_db(tmp: Path, name: str, seed: bool = True) -> Path:
    p = tmp / name
    # 用 Python db 在指定路径建库并填充初始数据
    with mock.patch.object(config, "DB_PATH", p):
        db._INITIALIZED = False
        db._WAL_READY = None
        db.init_db()
        if seed:
            now = db.now()
            for i, (title, dl, order) in enumerate([
                ("葬送的芙莉莲", 1, 1), ("致命的顺从", 0, 2),
                ("棺姬嘉依卡", 0, 3), ("Re：Zero", 1, 4),
            ], start=1):
                db.execute(
                    "INSERT INTO watchlist(title, downloaded, sort_order, source, created_at, updated_at) VALUES (?,?,?,'manual',?,?)",
                    (title, dl, order, now, now),
                )
            # 媒体文件（供 match_files / items 的本地匹配用）
            media_seed = [
                ("Frieren.S01E01.mkv", f"D:/Anime/Frieren/Frieren.S01E01.mkv", "Frieren", "葬送的芙莉莲"),
                ("会长大人是女仆 01.mkv", f"D:/Anime/会长是女仆大人/会长大人是女仆 01.mkv", "会长是女仆大人", ""),
                ("Re Zero S01E01.mkv", f"D:/Anime/ReZero/Re Zero S01E01.mkv", "Re Zero", ""),
            ]
            for filename, path, guess, cn in media_seed:
                db.execute(
                    "INSERT INTO media_files(path, filename, size, title_guess, title_cn, season_no, episode_no) "
                    "VALUES (?,?,?,?,?,?,?)",
                    (path, filename, 1000, guess, cn, 1, 1),
                )
    return p


def snapshot(p: Path):
    with mock.patch.object(config, "DB_PATH", p):
        db._INITIALIZED = False
        rows = db.rows("SELECT id, title, downloaded, sort_order, source FROM watchlist ORDER BY id")
    return rows


with tempfile.TemporaryDirectory(prefix="wl-parity-") as td:
    tmp = Path(td)

    def py_op(fn, *args, seed=True):
        p = make_db(tmp, f"py_{abs(hash(fn.__name__ + str(args)))}_{count}.db", seed)
        with mock.patch.object(config, "DB_PATH", p):
            db._INITIALIZED = False
            result = fn(*args)
        return result, snapshot(p), p

    def rs_op(op, extra, seed_db: Path):
        # 复制 seed_db 的内容到新路径给 Rust 操作
        rp = tmp / f"rs_{op}_{count}.db"
        shutil.copy(seed_db, rp)
        for suffix in ("-wal", "-shm"):
            s = Path(str(seed_db) + suffix)
            if s.exists():
                shutil.copy(s, str(rp) + suffix)
        payload = {"op": op, "db_path": str(rp), "defaults": DEFAULTS, **extra}
        result = run_cli(payload)
        return result, snapshot(rp)

    # 先造一个 seed 库供复制
    seed = make_db(tmp, "seed.db")

    # set_downloaded
    py_r, py_snap, _ = py_op(watchlist.set_downloaded, 2, True)
    rs_r, rs_snap = rs_op("set_downloaded", {"item_id": 2, "downloaded": True}, seed)
    check("set_downloaded.result", py_r, rs_r)
    check("set_downloaded.snapshot", py_snap, rs_snap)

    # add
    py_r, py_snap, _ = py_op(watchlist.add, "新番", False)
    rs_r, rs_snap = rs_op("add", {"title": "新番", "downloaded": False}, seed)
    check("add.result", py_r, rs_r)
    check("add.snapshot", py_snap, rs_snap)

    # add 空标题
    py_r, py_snap, _ = py_op(watchlist.add, "   ", False)
    rs_r, rs_snap = rs_op("add", {"title": "   ", "downloaded": False}, seed)
    check("add_empty.result", py_r, rs_r)

    # rename
    py_r, py_snap, _ = py_op(watchlist.rename, 1, "  新标题  ")
    rs_r, rs_snap = rs_op("rename", {"item_id": 1, "title": "  新标题  "}, seed)
    check("rename.result", py_r, rs_r)
    check("rename.snapshot", py_snap, rs_snap)

    # remove
    py_r, py_snap, _ = py_op(watchlist.remove, 3)
    rs_r, rs_snap = rs_op("remove", {"item_id": 3}, seed)
    check("remove.result", py_r, rs_r)
    check("remove.snapshot", py_snap, rs_snap)

    # move / move_top（用 sort_order 已知库）
    py_r, py_snap, _ = py_op(watchlist.move, 2, 1)
    rs_r, rs_snap = rs_op("move", {"item_id": 2, "delta": 1}, seed)
    check("move.result", py_r, rs_r)
    check("move.snapshot", py_snap, rs_snap)

    py_r, py_snap, _ = py_op(watchlist.move_top, 3)
    rs_r, rs_snap = rs_op("move_top", {"item_id": 3}, seed)
    check("move_top.result", py_r, rs_r)
    check("move_top.snapshot", py_snap, rs_snap)

    # import_text（追加 + 覆盖）
    imp_text = "已下载：\n福星小子\n\n未下载：\n进击的巨人\n"
    for replace in (False, True):
        py_r, py_snap, _ = py_op(watchlist.import_text, imp_text, replace)
        rs_r, rs_snap = rs_op("import_text", {"text": imp_text, "replace": replace}, seed)
        check(f"import_text.replace={replace}.result", py_r, rs_r)
        check(f"import_text.replace={replace}.snapshot", py_snap, rs_snap)

    # match_files / items 用同一份 media 索引（在 seed 库路径下构建，绝不读真实库）
    with mock.patch.object(config, "DB_PATH", seed):
        db._INITIALIZED = False
        db._WAL_READY = None
        media = watchlist.media_index()
    media_json = [
        {
            "id": r["id"], "filename": r.get("filename", ""), "path": r.get("path", ""),
            "title_raw": r.get("title_raw", ""), "title_guess": r.get("title_guess", ""),
            "title_cn": r.get("title_cn", ""), "season_no": r.get("season_no"),
            "episode_no": r.get("episode_no"), "display_title": r.get("display_title", ""),
            "completed": r.get("completed", 0), "title_hay": r["_title_hay"],
            "full_hay": r["_full_hay"], "tokens": sorted(r["_tokens"]),
        }
        for r in media
    ]
    for title in ["葬送的芙莉莲", "致命的顺从", "会长大人是女仆", "Re：Zero", "不存在的作品"]:
        py_r = watchlist.match_files(title, media)
        py_r = {"count": py_r[0], "shown": py_r[1], "keyword": py_r[2]}
        rs_r = run_cli({"op": "match_files", "title": title, "media": media_json})
        check(f"match_files({title})", py_r, rs_r)

    # items（相同 watchlist 库 + 相同 media）
    with mock.patch.object(config, "DB_PATH", seed):
        db._INITIALIZED = False
        py_r = watchlist.items("")
    rs_r = run_cli({"op": "items", "db_path": str(seed), "keyword": "", "media": media_json, "defaults": DEFAULTS})
    # 库里 id 会因 Python/Rust 各自建库一致，逐字段比对
    check("items", py_r, rs_r)

print(f"magic-watchlist parity 用例总数: {count}")
print(f"不一致数: {len(mismatch)}")
for label, py, rs in mismatch[:20]:
    print("---")
    print("CASE:", label)
    print("PY :", json.dumps(py, ensure_ascii=False, default=str)[:500])
    print("RS :", json.dumps(rs, ensure_ascii=False, default=str)[:500])
if mismatch:
    sys.exit(1)
print("ALL_OK")
