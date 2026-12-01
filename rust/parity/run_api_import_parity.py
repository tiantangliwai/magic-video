"""Api 导入/词典方法 parity：Python Api vs Rust dispatch（双隔离库）。

覆盖纯 DB + 字符串批次：clean_watched_list / commit_import / commit_import_list /
read_import_file / dictionary_status。每个 case 在独立子进程里跑 Python（环境变量在
import 前设定），对比返回值 + 受影响表的最终内容。

用法：
  python rust/parity/run_api_import_parity.py
"""
import json
import os
import sqlite3
import subprocess
import sys
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PARITY_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, PARITY_DIR)
from _guard import guard  # noqa: E402  必须在 import app.* 之前装硬闸

BASE = str(guard(os.path.join(ROOT, "data", "_api_import_parity")))
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
_RUN = uuid.uuid4().hex[:8]
PY_DB = os.path.join(BASE, f"py_{_RUN}")
RS_DB = os.path.join(BASE, f"rs_{_RUN}")
SAMPLE = os.path.join(BASE, f"sample_{_RUN}.txt")
sys.path.insert(0, ROOT)

EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")

WATCHED_SQL = (
    "SELECT id,title,title_cn,match_by,season_no,episode_from,episode_to,source,status "
    "FROM watched_list ORDER BY id"
)
ALIAS_SQL = "SELECT raw_title,title_cn,title_orig,source,verified FROM name_alias ORDER BY raw_title"

SEED_SQL = [
    ("DELETE FROM watched_list", ()),
    ("DELETE FROM name_alias", ()),
    ("DELETE FROM subjects", ()),
    ("DELETE FROM scrape_cache", ()),
    ("INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source,match_by,status) "
     "VALUES (1,?,?,1,1,12,'manual','none','watched')", ("葬送的芙莉莲 - 完", None)),
    ("INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source,match_by,status) "
     "VALUES (2,?,?,1,1,3,'manual','user','watched')", ("棺姬嘉依卡", "棺姬嘉依卡")),
    ("INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source,match_by,status) "
     "VALUES (3,?,?,2,1,26,'manual','none','watched')", ("完", None)),
    ("INSERT INTO scrape_cache(raw_title,status,created_at) VALUES (?,'hit',datetime('now','localtime'))",
     ("A",)),
]

REC_KEEP = {
    "raw_text": "测试 1-12", "title": "测试作品", "title_cn": "测试作品",
    "match_by": "native", "season_no": 1, "episode_from": 1, "episode_to": 12,
    "note": "", "cn_edited": False,
}
REC_PENDING = {
    "raw_text": "外资作品 1-6", "title": "Foreign Show", "title_cn": "",
    "match_by": "none", "season_no": 1, "episode_from": 1, "episode_to": 6,
    "note": "", "cn_edited": False,
}
REC_EDITED = {
    "raw_text": "改名作品 1-3", "title": "Renamed Show", "title_cn": "改名作品",
    "match_by": "none", "season_no": 1, "episode_from": 1, "episode_to": 3,
    "note": "", "cn_edited": True,
}

CASES = [
    ("clean_watched_list", [True], [WATCHED_SQL]),
    ("clean_watched_list", [False], [WATCHED_SQL]),
    ("commit_import", [[dict(REC_KEEP)]], [WATCHED_SQL, ALIAS_SQL]),
    ("commit_import", [[dict(REC_PENDING)]], [WATCHED_SQL]),
    ("commit_import", [[dict(REC_EDITED)]], [WATCHED_SQL, ALIAS_SQL]),
    ("commit_import_list", [[
        {"title": "葬送的芙莉莲", "title_cn": "", "season_no": 1, "episode_to": 24},
        {"title": "棺姬嘉依卡", "title_cn": "不该覆盖", "season_no": 1, "episode_to": 1},
        {"title": "新作品", "title_cn": "新作品", "match_by": "native", "season_no": 1,
         "episode_from": 1, "episode_to": 5, "raw_text": "新作品 1-5", "note": ""},
    ]], [WATCHED_SQL, ALIAS_SQL]),
    ("read_import_file", [SAMPLE], []),
    ("dictionary_status", [], ["SELECT COUNT(*) FROM name_alias"]),
]


def seed(db_path):
    os.makedirs(db_path, exist_ok=True)
    env = dict(os.environ)
    env["MAGIC_VIDEO_DATA_DIR"] = db_path
    code = GUARD_CODE + (
        "import sys,json;"
        "sys.path.insert(0, " + repr(ROOT) + ");"
        "from app import db as d;"
        "d.init_db();"
        "sqls=json.loads(sys.argv[1]);"
        "[d.execute(s,p) for s,p in sqls]"
    )
    p = subprocess.run([sys.executable, "-c", code, json.dumps(SEED_SQL, ensure_ascii=False)],
                       text=True, encoding="utf-8", capture_output=True, env=env)
    if p.returncode != 0:
        raise RuntimeError(f"seed failed: {p.stderr[-600:]}")


def run_py_child(db_path, name, args):
    env = dict(os.environ)
    env["MAGIC_VIDEO_DATA_DIR"] = db_path
    code = GUARD_CODE + (
        "import json,sys;"
        "sys.path.insert(0, " + repr(ROOT) + ");"
        "from app import api as m;"
        "api=m.Api();"
        "r=getattr(api,sys.argv[1])(*json.loads(sys.argv[2]));"
        "print(json.dumps(r,ensure_ascii=False,default=str))"
    )
    p = subprocess.run([sys.executable, "-c", code, name, json.dumps(args, ensure_ascii=False)],
                       text=True, encoding="utf-8", capture_output=True, env=env)
    if p.returncode != 0:
        return {"exc": p.stderr[-300:]}
    try:
        return json.loads(p.stdout.strip().splitlines()[-1])
    except Exception:
        return {"raw": p.stdout[-300:]}


def norm(v):
    if isinstance(v, dict):
        return {k: norm(x) for k, x in v.items()
                if k not in ("row", "created_at", "updated_at", "last_played_at", "checked_at")}
    if isinstance(v, list):
        return [norm(x) for x in v]
    return v


def snapshot(db_path, sqls):
    conn = sqlite3.connect(os.path.join(db_path, "library.db"))
    try:
        return [conn.execute(sql).fetchall() for sql in sqls]
    finally:
        conn.close()


def main():
    os.makedirs(BASE, exist_ok=True)
    with open(SAMPLE, "w", encoding="utf-8") as fh:
        fh.write("葬送的芙莉莲 1-12\n棺姬嘉依卡 1-26\n")
    bad = 0
    for ci, (name, args, sqls) in enumerate(CASES):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        seed(py_db)
        py_val = norm(run_py_child(py_db, name, args))
        py_rows = snapshot(py_db, sqls)

        seed(rs_db)
        env = dict(os.environ)
        env["MAGIC_VIDEO_DATA_DIR"] = rs_db
        proc = subprocess.run(
            [EXE, "--api-parity"],
            input=json.dumps({"name": name, "args": args}, ensure_ascii=False) + "\n",
            text=True, encoding="utf-8", capture_output=True, env=env,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            print(f"FAIL {name}: rust exe error {proc.stderr[-300:]}")
            bad += 1
            continue
        rs_val = norm(json.loads(proc.stdout).get("value"))
        rs_rows = snapshot(rs_db, sqls)

        if py_val != rs_val or py_rows != rs_rows:
            bad += 1
            if bad <= 12:
                print(f"MISMATCH {name} {args}:\n"
                      f"  py_val={json.dumps(py_val, ensure_ascii=False)[:400]}\n"
                      f"  rs_val={json.dumps(rs_val, ensure_ascii=False)[:400]}\n"
                      f"  py_rows={str(py_rows)[:400]}\n  rs_rows={str(rs_rows)[:400]}")
    print(f"api import parity: {len(CASES)-bad}/{len(CASES)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
