"""magic-db 跨语言 parity：app/db.py vs Rust CLI。
全过程使用临时库；先装 db_guard 再切 config.DB_PATH，绝不碰 D:/magicvideo/library.db。
"""
from __future__ import annotations

import json
import re
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

# 必须在 patch config.DB_PATH 之前安装守卫：守卫会固定真实库路径。
db_guard.install()

from app import config, db  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "db_parity_cli.exe"
if not CLI.exists():
    print(f"ERROR: 未找到 {CLI}")
    sys.exit(2)

REAL_DB = Path(config.DB_PATH).resolve()
REAL_MTIME = REAL_DB.stat().st_mtime_ns if REAL_DB.exists() else None
DEFAULTS = {str(k): v for k, v in config.DEFAULTS.items()}


def op_rows(sql, params=()):
    return db.rows(sql, params)


def op_row(sql, params=()):
    return db.row(sql, params)


def op_scalar(sql, params=()):
    return db.scalar(sql, params)


def op_execute(sql, params=()):
    return db.execute(sql, params)


def op_executemany(sql, payload):
    return db.executemany(sql, payload)


def op_get_setting(key, default=None):
    return db.get_setting(key, default)


def op_get_int(key, default=0):
    return db.get_int(key, default)


def op_all_settings():
    return db.all_settings()


def op_is_busy(message):
    return db.is_busy(sqlite3.OperationalError(message))


def build_ops():
    return [
        {"op": "init_db"},
        {"op": "rows", "sql": "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"},
        {"op": "rows", "sql": "PRAGMA table_info(media_files)"},
        {"op": "execute", "sql": "INSERT INTO directories(path) VALUES (?)", "params": ["D:/Anime"]},
        {"op": "execute", "sql": "INSERT INTO media_files(dir_id,path,filename,size) VALUES (?,?,?,?)",
         "params": [1, "D:/Anime/Show - 01.mkv", "Show - 01.mkv", 1000]},
        {"op": "execute", "sql": "INSERT INTO watch_progress(file_id,position_ms,percent) VALUES (?,?,?)",
         "params": [1, 60000, 25.5]},
        {"op": "execute", "sql": "INSERT INTO watch_sessions(file_id,from_ms,to_ms,watched_ms) VALUES (?,?,?,?)",
         "params": [1, 0, 60000, 60000]},
        {"op": "scalar", "sql": "SELECT COUNT(*) FROM media_files"},
        {"op": "rows", "sql": "SELECT id,path,filename,size,status FROM media_files ORDER BY id"},
        {"op": "row", "sql": "SELECT file_id,position_ms,percent,completed FROM watch_progress WHERE file_id=?",
         "params": [1]},
        {"op": "executemany", "sql": "INSERT INTO watched_list(title,source) VALUES (?,?)",
         "payload": [["A", "manual"], ["B", "manual"]]},
        {"op": "rows", "sql": "SELECT id,title,source,status FROM watched_list ORDER BY id"},
        {"op": "set_setting", "key": "theme", "value": "dark"},
        {"op": "set_setting", "key": "poster_columns", "value": 4},
        {"op": "get_setting", "key": "theme", "default": None},
        {"op": "get_setting", "key": "__missing__", "default": None},
        {"op": "get_setting", "key": "__missing__", "default": "fallback"},
        {"op": "get_int", "key": "poster_columns", "default": 0},
        {"op": "all_settings"},
        {"op": "write_count"},
        {"op": "execute", "sql": "UPDATE media_files SET title_cn=? WHERE id=?", "params": ["测试", 1]},
        {"op": "rows", "sql": "SELECT id,title_cn FROM media_files ORDER BY id"},
        {"op": "write_count"},
        {"op": "is_busy", "message": "database is locked"},
        {"op": "is_busy", "message": "UNIQUE constraint failed: watchlist.title"},
        {"op": "now"},
        {"op": "checkpoint"},
    ]


def py_call(item):
    op = item["op"]
    if op == "init_db":
        db.init_db()
        return None
    if op == "rows":
        return op_rows(item["sql"], item.get("params", ()))
    if op == "row":
        return op_row(item["sql"], item.get("params", ()))
    if op == "scalar":
        return op_scalar(item["sql"], item.get("params", ()))
    if op == "execute":
        return op_execute(item["sql"], item.get("params", ()))
    if op == "executemany":
        return op_executemany(item["sql"], item["payload"])
    if op == "set_setting":
        db.set_setting(item["key"], item["value"])
        return None
    if op == "get_setting":
        return op_get_setting(item["key"], item.get("default"))
    if op == "get_int":
        return op_get_int(item["key"], item.get("default", 0))
    if op == "all_settings":
        return op_all_settings()
    if op == "write_count":
        return db.write_count()
    if op == "is_busy":
        return op_is_busy(item["message"])
    if op == "now":
        return db.now()
    if op == "checkpoint":
        db.checkpoint()
        return None
    raise AssertionError(f"unknown op: {op}")


def normalize(value):
    return json.loads(json.dumps(value, ensure_ascii=False, sort_keys=True, default=str))


def main():
    ops = build_ops()
    with tempfile.TemporaryDirectory(prefix="magic-db-parity-") as tmp:
        tmp = Path(tmp)
        py_dir = tmp / "py"
        rs_dir = tmp / "rs"
        py_dir.mkdir()
        rs_dir.mkdir()

        old_data_dir, old_db_path = config.DATA_DIR, config.DB_PATH
        old_cover, old_log = config.COVER_DIR, config.LOG_DIR
        config.DATA_DIR = py_dir
        config.DB_PATH = py_dir / "library.db"
        config.COVER_DIR = py_dir / "covers"
        config.LOG_DIR = py_dir / "logs"
        db._INITIALIZED = False
        db._WAL_READY = None
        db._WRITE_COUNT = 0

        try:
            py_results = []
            for item in ops:
                try:
                    py_results.append({"ok": True, "value": normalize(py_call(item))})
                except Exception as exc:  # parity 失败要显示具体异常
                    py_results.append({"ok": False, "error": f"{type(exc).__name__}: {exc}"})

            payload = "".join(
                json.dumps({**item, "path": str(rs_dir / "library.db"), "defaults": DEFAULTS},
                           ensure_ascii=False) + "\n"
                for item in ops
            )
            proc = subprocess.run(
                [str(CLI)], input=payload, capture_output=True, text=True,
                encoding="utf-8", timeout=180,
            )
            if proc.returncode != 0:
                print("Rust CLI 失败:", proc.stderr[:2000])
                sys.exit(2)
            lines = [line for line in proc.stdout.splitlines() if line.strip()]
            if len(lines) != len(ops):
                print(f"CLI 输出行数不匹配: {len(lines)} vs {len(ops)}")
                sys.exit(2)
            rs_results = [json.loads(line) for line in lines]
        finally:
            config.DATA_DIR, config.DB_PATH = old_data_dir, old_db_path
            config.COVER_DIR, config.LOG_DIR = old_cover, old_log
            db._INITIALIZED = False
            db._WAL_READY = None
            db._WRITE_COUNT = 0

    if REAL_MTIME is not None and REAL_DB.stat().st_mtime_ns != REAL_MTIME:
        print("严重错误：真实库 mtime 发生变化！")
        sys.exit(2)

    mismatches = []
    for item, py, rs in zip(ops, py_results, rs_results):
        op = item["op"]
        if op == "now":
            if py.get("ok") and isinstance(py.get("value"), str) and isinstance(rs.get("result"), str):
                if not re.fullmatch(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}", rs["result"]):
                    mismatches.append((op, py, rs, "now 格式不符"))
            else:
                mismatches.append((op, py, rs, "now 类型不符"))
            continue
        expected = py["value"] if py["ok"] else {"error": py["error"]}
        actual = rs.get("result") if "result" in rs else {"error": rs.get("error")}
        if normalize(expected) != normalize(actual):
            mismatches.append((op, py, rs, None))

    print(f"magic-db parity 用例总数: {len(ops)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        for op, py, rs, note in mismatches[:10]:
            print(f"\n--- op={op} {note or ''} ---")
            print("PY:", json.dumps(py, ensure_ascii=False)[:1200])
            print("RS:", json.dumps(rs, ensure_ascii=False)[:1200])
        sys.exit(1)
    print("ALL_DB_PARITY_OK")


if __name__ == "__main__":
    main()
