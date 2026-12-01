"""Api 目录/重定位/备份方法 parity：Python Api vs Rust dispatch（双隔离库）。

覆盖：add_directory / remove_directory / preview_relocate / apply_relocate /
export_backup / import_backup(merge, overwrite)。

每个 case 用唯一目录，子进程在 import app.* 前装硬闸；overwrite 会 DELETE 10 表，
因此**每个 case 都用全新库**，不复用。对比返回值 + 受影响表快照。
"""
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PARITY_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, PARITY_DIR)
from _guard import guard  # noqa: E402

BASE = str(guard(os.path.join(ROOT, "data", "_api_io_parity")))
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
_RUN = uuid.uuid4().hex[:8]
EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")

SEED_SQL = [
    ("INSERT INTO directories(id,path,enabled) VALUES (1,?,1)", [os.path.join(BASE, f"old_{_RUN}")]),
    ("INSERT INTO media_files(id,path,filename,dir_id,size,status) VALUES (1,?,'a.mkv',1,1000,'new')",
     [os.path.join(BASE, f"old_{_RUN}", "a.mkv")]),
    ("INSERT INTO media_files(id,path,filename,dir_id,size,status,missing_since) VALUES (2,?,'b.mkv',1,2000,'new','2026-01-01 00:00:00')",
     [os.path.join(BASE, f"old_{_RUN}", "b.mkv")]),
    ("INSERT INTO watched_list(id,title,title_cn,season_no,episode_to) VALUES (1,'A','A剧',1,3)", []),
    ("INSERT INTO watch_progress(file_id,position_ms,completed) VALUES (1,1000,0)", []),
]

OLD = os.path.join(BASE, f"old_{_RUN}")
NEW = os.path.join(BASE, f"new_{_RUN}")
BACKUP_IN = os.path.join(BASE, f"seed_backup_{_RUN}.json")

# (name, args, check_sql, setup_extra)
CASES = [
    ("remove_directory", [1], "SELECT id,path FROM directories ORDER BY id", None),
    ("add_directory", [OLD], "SELECT id,path,enabled FROM directories ORDER BY id", None),
    ("preview_relocate", [OLD, NEW], None, None),
    ("preview_relocate", ["", NEW], None, None),
    ("preview_relocate", [OLD, OLD], None, None),
    ("apply_relocate", [OLD, NEW],
     "SELECT id,path,filename,dir_id,missing_since IS NULL AS cleared FROM media_files ORDER BY id", "new_files"),
    ("export_backup", [], None, None),
]


def seed(db_path, extra=None):
    os.makedirs(db_path, exist_ok=True)
    os.makedirs(OLD, exist_ok=True)
    if extra == "new_files":
        os.makedirs(os.path.join(NEW, "sub"), exist_ok=True)
        for name in ("a.mkv", "b.mkv"):
            p = os.path.join(NEW, "sub", name)
            if not os.path.exists(p):
                with open(p, "wb") as fh:
                    fh.write(b"")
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
        return {
            k: norm(x, db)
            for k, x in v.items()
            if k not in ("created_at", "updated_at", "last_scan_at", "exported_at", "auto_backup")
        }
    if isinstance(v, list):
        return [norm(x, db) for x in v]
    if isinstance(v, str) and db and db in v:
        v = v.replace(db, "<DATA>")
        # 备份文件名带秒级时间戳，两边调用时刻不同
        import re
        return re.sub(r"magicvideo-backup-\d{8}-\d{6}", "magicvideo-backup-<TS>", v)
    return v


def make_backup_source():
    """用 Python 导出一份种子备份，供 import_backup 两边读取同一文件。"""
    db_path = os.path.join(BASE, f"source_{_RUN}")
    seed(db_path)
    val = run_py_child(db_path, "export_backup", [])
    path = val.get("path", "")
    if not path or not os.path.isfile(path):
        raise RuntimeError(f"无法生成种子备份：{val}")
    shutil.copyfile(path, BACKUP_IN)
    return BACKUP_IN


def main():
    make_backup_source()
    cases = CASES + [
        ("import_backup", [BACKUP_IN, "merge"],
         "SELECT id,title,title_cn FROM watched_list ORDER BY id", None),
        ("import_backup", [BACKUP_IN, "overwrite"],
         "SELECT id,title,title_cn FROM watched_list ORDER BY id", None),
        ("import_backup", [BACKUP_IN, "bad"], None, None),
        ("import_backup", [os.path.join(BASE, "not-exist.json"), "merge"], None, None),
    ]
    bad = 0
    for ci, (name, args, check_sql, extra) in enumerate(cases):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        seed(py_db, extra)
        py_val = norm(run_py_child(py_db, name, args), py_db)
        py_rows = (sqlite3.connect(os.path.join(py_db, "library.db")).execute(check_sql).fetchall()
                   if check_sql else None)

        seed(rs_db, extra)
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
    print(f"api io parity: {len(cases)-bad}/{len(cases)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
