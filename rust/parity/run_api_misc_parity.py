"""Api 杂项方法 parity：Python Api vs Rust dispatch（双隔离库）。

覆盖：dismiss_missing / diagnose_library / list_backups / watched_folders。
每个 case 用独立唯一目录（不删除任何文件），子进程在 import app.* 之前装硬闸。
对比返回值 + dismiss_missing 受影响表最终内容。

用法：python rust/parity/run_api_misc_parity.py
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
from _guard import guard  # noqa: E402

BASE = str(guard(os.path.join(ROOT, "data", "_api_misc_parity")))
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
_RUN = uuid.uuid4().hex[:8]
EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")

# 共享真实目录：两边库用同一路径，watched_folders / diagnose_library 才有正向覆盖
SHARED_DIR = os.path.join(BASE, f"shared_{_RUN}")
VIDEO_DIR = os.path.join(SHARED_DIR, "videos")
MISSING_DIR = os.path.join(SHARED_DIR, "missing_videos")
VIDEO1 = os.path.join(VIDEO_DIR, "show1.mkv")
VIDEO2 = os.path.join(VIDEO_DIR, "show2.mkv")
VIDEO3 = os.path.join(MISSING_DIR, "gone.mkv")
for _d in (BASE, VIDEO_DIR):
    os.makedirs(_d, exist_ok=True)
for _f in (VIDEO1, VIDEO2):
    if not os.path.exists(_f):
        with open(_f, "wb") as fh:
            fh.write(b"")

SEED_SQL = [
    ("INSERT INTO directories(id,path,enabled,last_scan_at,file_count) VALUES (1,?,1,'2026-01-01 00:00:00',2)", [VIDEO_DIR]),
    ("INSERT INTO directories(id,path,enabled,last_scan_at,file_count) VALUES (2,?,0,NULL,1)", [MISSING_DIR]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_guess,title_cn,dir_id,size,status,season_no,episode_no) VALUES (1,?,'show1.mkv','葬送的芙莉莲','葬送的芙莉莲','葬送的芙莉莲',1,1000,'new',1,1)", [VIDEO1]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_guess,title_cn,dir_id,size,status,season_no,episode_no,missing_since) VALUES (2,?,'show2.mkv','葬送的芙莉莲','葬送的芙莉莲','葬送的芙莉莲',1,2000,'new',1,2,'2026-01-01 00:00:00')", [VIDEO2]),
    ("INSERT INTO media_files(id,path,filename,title_raw,dir_id,size,status,missing_since) VALUES (3,?,'gone.mkv','未知作品',2,3000,'new','2026-01-01 00:00:00')", [VIDEO3]),
    ("INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source) VALUES (1,'葬送的芙莉莲','葬送的芙莉莲',1,1,12,'manual')", []),
    ("INSERT INTO watch_progress(file_id,position_ms,completed) VALUES (1,0,0)", []),
    ("UPDATE media_files SET status='new' WHERE id=1", []),
]

CASES = [
    ("dismiss_missing", [[1, 2, 999, "x", -1]],
     "SELECT id, deleted_at IS NOT NULL AS d FROM media_files ORDER BY id"),
    ("dismiss_missing", [[]],
     "SELECT id, deleted_at IS NOT NULL AS d FROM media_files ORDER BY id"),
    ("diagnose_library", [], None),
    ("watched_folders", [], None),
    ("list_backups", [], None),
    ("set_embed_player", [True], None),
    ("set_embed_player", ["0"], None),
    ("player_adjacent", [1, "next"], None),
    ("player_adjacent", [2, "prev"], None),
    ("player_adjacent", [999, "next"], None),
    ("player_adjacent", ["x", "next"], None),
    ("get_delete_candidates", [[1], ""], None),
    ("get_delete_candidates", [[2], ""], None),
    ("get_delete_candidates", [[], ""], None),
    # 成功分支会真开 explorer，只测失败分支
    ("open_watched_folder", ["x"], None),
    ("open_watched_folder", [999], None),
]


def seed(db_path):
    os.makedirs(db_path, exist_ok=True)
    backup_dir = os.path.join(db_path, "backups")
    os.makedirs(backup_dir, exist_ok=True)
    backup = os.path.join(backup_dir, "magicvideo-backup-20260101-000000.json")
    if not os.path.exists(backup):
        with open(backup, "w", encoding="utf-8") as fh:
            fh.write("{}")
    os.utime(backup, (1735689600, 1735689600))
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


def norm(v, db=None):
    if isinstance(v, dict):
        return {k: norm(x, db) for k, x in v.items() if k not in ("created_at", "updated_at", "last_scan_at")}
    if isinstance(v, list):
        return [norm(x, db) for x in v]
    if isinstance(v, str) and db and db in v:
        return v.replace(db, "<DATA>")
    return v


def main():
    bad = 0
    for ci, (name, args, check_sql) in enumerate(CASES):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        seed(py_db)
        py_val = norm(run_py_child(py_db, name, args), py_db)
        py_rows = (sqlite3.connect(os.path.join(py_db, "library.db")).execute(check_sql).fetchall()
                   if check_sql else None)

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
        rs_val = norm(json.loads(proc.stdout).get("value"), rs_db)
        rs_rows = (sqlite3.connect(os.path.join(rs_db, "library.db")).execute(check_sql).fetchall()
                   if check_sql else None)

        if py_val != rs_val or py_rows != rs_rows:
            bad += 1
            if bad <= 12:
                print(f"MISMATCH {name} {args}:\n  py_val={json.dumps(py_val, ensure_ascii=False)[:400]} rows={py_rows}\n"
                      f"  rs_val={json.dumps(rs_val, ensure_ascii=False)[:400]} rows={rs_rows}")
    print(f"api misc parity: {len(CASES)-bad}/{len(CASES)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
