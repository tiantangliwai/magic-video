"""Api 写方法 parity：Python Api vs Rust dispatch（双隔离库）。
每个 case 在独立子进程里跑 Python（环境变量在 import 前设定），避免 DB_PATH import 时固定。
对比返回值 + 受影响表最终内容。
用法：
  python run_api_write_parity.py            # 主进程：编排
  python run_api_write_parity.py --py <db> <name> <jsonargs> <check_sql>  # Python 子进程
"""
import json
import os
import shutil
import sqlite3
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PARITY_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, PARITY_DIR)
from _guard import guard  # noqa: E402  必须在 import app.* 之前装硬闸

BASE = str(guard(os.path.join(ROOT, "data", "_api_write_parity")))
# 子进程在 import app.* 之前也装同一道闸；db_path 由 env 传入。
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
# 每个 case 用唯一目录，避免任何删除操作（沙箱回收站拦截）
import uuid
_RUN = uuid.uuid4().hex[:8]
PY_DB = os.path.join(BASE, f"py_{_RUN}")
RS_DB = os.path.join(BASE, f"rs_{_RUN}")
sys.path.insert(0, ROOT)

EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")

CASES = [
    ("mark_watched", [1], "SELECT file_id,completed,position_ms FROM watch_progress WHERE file_id=1"),
    ("mark_unwatched", [1], "SELECT file_id,completed,position_ms FROM watch_progress WHERE file_id=1"),
    ("reset_progress", [1], "SELECT file_id,completed,position_ms FROM watch_progress WHERE file_id=1"),
    ("batch_mark", [[1, 2, 999, "x"], "watched"], "SELECT file_id,completed FROM watch_progress ORDER BY file_id"),
    ("dismiss_continue_watching", [1, False], "SELECT file_id,dismissed_at IS NOT NULL AS d FROM watch_progress WHERE file_id=1"),
    ("dismiss_continue_watching", [1, True], "SELECT file_id,dismissed_at IS NOT NULL AS d FROM watch_progress WHERE file_id=1"),
    ("set_watched_season", [1, "S2"], "SELECT id,season_no FROM watched_list WHERE id=1"),
    ("set_watched_season", [1, ""], "SELECT id,season_no FROM watched_list WHERE id=1"),
    ("set_episode", [1, 2, 5], "SELECT id,season_no,episode_no,episode_source FROM media_files WHERE id=1"),
    ("save_work_meta", ["测试作品", 8, "标签A,标签B"], "SELECT work_key,rating,tags FROM work_meta"),
    ("set_directory_enabled", [1, False], "SELECT id,enabled FROM directories WHERE id=1"),
    ("clear_scrape_cache", [], "SELECT COUNT(*) AS n FROM scrape_cache"),
    ("delete_history_session", [1], "SELECT id FROM watch_sessions"),
    ("delete_watched", [1], "SELECT id FROM watched_list"),
]


SEED_SQL = [
    ("DELETE FROM watch_progress", ()),
    ("DELETE FROM watch_sessions", ()),
    ("DELETE FROM watched_list", ()),
    ("DELETE FROM media_files", ()),
    ("DELETE FROM directories", ()),
    ("DELETE FROM scrape_cache", ()),
    ("DELETE FROM work_meta", ()),
    ("INSERT INTO directories(id,path,file_count,enabled) VALUES (1,?,2,1)", ("D:/v",)),
    ("INSERT INTO media_files(id,path,filename,title_guess,title_cn,dir_id,size,status) VALUES (1,?,?,?,?,1,1000,'new')",
     ("D:/v/a.mkv", "a.mkv", "A", "A剧")),
    ("INSERT INTO media_files(id,path,filename,title_guess,dir_id,size,status) VALUES (2,?,?,?,1,2000,'new')",
     ("D:/v/b.mkv", "b.mkv", "B")),
    ("INSERT INTO watch_progress(file_id,position_ms,duration_ms,completed) VALUES (1,60000,100000,0)", ()),
    ("INSERT INTO watch_sessions(id,file_id,started_at) VALUES (1,1,datetime('now','localtime'))", ()),
    ("INSERT INTO watched_list(id,title,title_cn,season_no,source) VALUES (1,?,?,1,'manual')", ("A", "A剧")),
    ("INSERT INTO scrape_cache(raw_title,status,created_at) VALUES (?,'hit',datetime('now','localtime'))", ("A",)),
]


def seed(db_path):
    """子进程：import 前设 env，保证 DB_PATH 正确。目录已由调用方保证唯一。"""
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
        raise RuntimeError(f"seed failed: {p.stderr[-500:]}")


def run_py_child(db_path, name, args):
    """子进程：import 前设好环境变量，执行 Python Api 方法。"""
    env = dict(os.environ)
    env["MAGIC_VIDEO_DATA_DIR"] = db_path
    code = GUARD_CODE + (
        "import json,os,sys;"
        "sys.path.insert(0, " + repr(ROOT) + ");"
        "from app import api as m;"
        "api=m.Api();"
        "r=getattr(api,sys.argv[1])(*json.loads(sys.argv[2]));"
        "print(json.dumps(r,ensure_ascii=False,default=str))"
    )
    p = subprocess.run([sys.executable, "-c", code, name, json.dumps(args, ensure_ascii=False)],
                       text=True, encoding="utf-8", capture_output=True, env=env)
    if p.returncode != 0:
        return {"exc": p.stderr[-200:]}
    try:
        return json.loads(p.stdout.strip().splitlines()[-1])
    except Exception:
        return {"raw": p.stdout[-300:]}


def norm(v):
    if isinstance(v, dict):
        return {k: norm(x) for k, x in v.items() if k not in ("row", "created_at", "updated_at", "last_played_at")}
    if isinstance(v, list):
        return [norm(x) for x in v]
    return v


def main():
    bad = 0
    for ci, (name, args, check_sql) in enumerate(CASES):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        # Python 库（子进程）
        seed(py_db)
        py_val = norm(run_py_child(py_db, name, args))
        py_rows = sqlite3.connect(os.path.join(py_db, "library.db")).execute(check_sql).fetchall()

        # Rust 库（主进程 seed + 子进程 exe）
        seed(rs_db)
        env = dict(os.environ)
        env["MAGIC_VIDEO_DATA_DIR"] = rs_db
        proc = subprocess.run([EXE, "--api-parity"],
                              input=json.dumps({"name": name, "args": args}, ensure_ascii=False) + "\n",
                              text=True, encoding="utf-8", capture_output=True, env=env)
        if proc.returncode != 0 or not proc.stdout.strip():
            print(f"FAIL {name}: rust exe error {proc.stderr[-300:]}")
            bad += 1
            continue
        rs_val = norm(json.loads(proc.stdout).get("value"))
        rs_rows = sqlite3.connect(os.path.join(rs_db, "library.db")).execute(check_sql).fetchall()

        if py_val != rs_val or py_rows != rs_rows:
            bad += 1
            if bad <= 12:
                print(f"MISMATCH {name} {args}:\n  py_val={json.dumps(py_val, ensure_ascii=False)[:250]} rows={py_rows}\n  rs_val={json.dumps(rs_val, ensure_ascii=False)[:250]} rows={rs_rows}")
    print(f"api write parity: {len(CASES)-bad}/{len(CASES)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
