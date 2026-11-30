"""验证 app/magic_db.pyd（PyO3 扩展）与 app/db.py 底座行为一致。
复用 run_db_parity 的 27 条样本；双临时库，先装 db_guard，绝不碰真实库。
"""
from __future__ import annotations

import importlib.util
import json
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

import run_db_parity as rp  # noqa: E402  导入即安装 db_guard

PYD = ROOT / "app" / "magic_db.pyd"
if not PYD.exists():
    print(f"ERROR: 未找到 {PYD}")
    sys.exit(2)

_spec = importlib.util.spec_from_file_location("magic_db", PYD)
rust = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rust)

from app import config, db  # noqa: E402


def rust_call(item, path):
    op = item["op"]
    if op == "init_db":
        return rust.init_db(str(path), rp.DEFAULTS)
    if op == "rows":
        return rust.rows(str(path), item["sql"], item.get("params", []))
    if op == "row":
        return rust.row(str(path), item["sql"], item.get("params", []))
    if op == "scalar":
        return rust.scalar(str(path), item["sql"], item.get("params", []))
    if op == "execute":
        return rust.execute(str(path), item["sql"], item.get("params", []))
    if op == "executemany":
        return rust.executemany(str(path), item["sql"], item["payload"])
    if op == "set_setting":
        return rust.set_setting(str(path), item["key"], item["value"])
    if op == "get_setting":
        return rust.get_setting(str(path), item["key"], item.get("default"), rp.DEFAULTS)
    if op == "get_int":
        return rust.get_int(str(path), item["key"], item.get("default", 0), rp.DEFAULTS)
    if op == "all_settings":
        return rust.all_settings(str(path), rp.DEFAULTS)
    if op == "write_count":
        return rust.write_count()
    if op == "is_busy":
        return rust.is_busy(item["message"])
    if op == "now":
        return rust.now()
    if op == "checkpoint":
        return rust.checkpoint(str(path), item.get("mode", "TRUNCATE"))
    raise AssertionError(f"unknown op: {op}")


def main():
    ops = rp.build_ops()
    with tempfile.TemporaryDirectory(prefix="magic-db-pyd-") as tmp:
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

        mismatches = []
        try:
            for item in ops:
                try:
                    py = rp.normalize(rp.py_call(item))
                    py_ok, py_value = True, py
                except Exception as exc:
                    py_ok, py_value = False, f"{type(exc).__name__}: {exc}"
                try:
                    rs_raw = rust_call(item, rs_dir / "library.db")
                    rs_ok, rs_value = True, rp.normalize(rs_raw)
                except Exception as exc:
                    rs_ok, rs_value = False, f"{type(exc).__name__}: {exc}"

                if item["op"] == "now":
                    okay = py_ok and rs_ok and isinstance(rs_raw, str) and re.fullmatch(
                        r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}", rs_raw)
                else:
                    okay = py_ok == rs_ok and (not py_ok or rp.normalize(py_value) == rp.normalize(rs_value))
                if not okay:
                    mismatches.append((item["op"], py_ok, py_value, rs_ok, rs_value))
        finally:
            config.DATA_DIR, config.DB_PATH = old_data_dir, old_db_path
            config.COVER_DIR, config.LOG_DIR = old_cover, old_log
            db._INITIALIZED = False
            db._WAL_READY = None
            db._WRITE_COUNT = 0

    if rp.REAL_MTIME is not None and rp.REAL_DB.stat().st_mtime_ns != rp.REAL_MTIME:
        print("严重错误：真实库 mtime 发生变化！")
        sys.exit(2)

    print(f"db .pyd parity 用例总数: {len(ops)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        for m in mismatches[:10]:
            print("\n---", m[0], "---")
            print("PY:", json.dumps(m[2], ensure_ascii=False)[:1200])
            print("RS:", json.dumps(m[4], ensure_ascii=False)[:1200])
        sys.exit(1)
    print("ALL_DB_PYD_PARITY_OK")


if __name__ == "__main__":
    main()
