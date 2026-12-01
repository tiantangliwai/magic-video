"""看过的列表←播放记录同步 parity：Python Api vs Rust dispatch（双隔离库）。

只测 sync_watched_from_history（sync_watched_auto 含 8s 节流时钟，不做自动对拍）。
对比返回值 + watched_list 最终内容。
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

BASE = str(guard(os.path.join(ROOT, "data", "_api_sync_parity")))
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
_RUN = uuid.uuid4().hex[:8]
EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")
NAME = f"测试番剧{_RUN[:5]}"

# 三种场景：干净插入 / 已有区间扩展 / 整部 NULL 覆盖
SCENARIOS = [
    # (额外种子 SQL)
    [],
    [("INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source) VALUES (1,?,?,1,1,2,'manual')", [NAME, NAME])],
    [("INSERT INTO watched_list(id,title,title_cn,season_no,episode_from,episode_to,source) VALUES (1,?,?,1,NULL,NULL,'playback')", [NAME, NAME])],
]

BASE_SEED = [
    ("INSERT INTO directories(id,path,enabled) VALUES (1,?,1)", [os.path.join(BASE, f"v{_RUN}")]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_cn,dir_id,size,status,season_no,episode_no) VALUES (1,?,'ep01.mkv',?,?,1,1000,'new',1,1)",
     [os.path.join(BASE, f"v{_RUN}", "ep01.mkv"), NAME, NAME]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_cn,dir_id,size,status,season_no,episode_no) VALUES (2,?,'ep02.mkv',?,?,1,1000,'new',1,2)",
     [os.path.join(BASE, f"v{_RUN}", "ep02.mkv"), NAME, NAME]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_cn,dir_id,size,status,season_no,episode_no) VALUES (3,?,'ep03.mkv',?,?,1,1000,'new',1,3)",
     [os.path.join(BASE, f"v{_RUN}", "ep03.mkv"), NAME, NAME]),
    ("INSERT INTO watch_progress(file_id,completed,position_ms) VALUES (1,1,100000),(2,1,100000),(3,1,100000)", []),
]
CHECK = "SELECT id,title,title_cn,season_no,episode_from,episode_to,source,match_by FROM watched_list ORDER BY id"


def seed(db_path, extra):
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
    p = subprocess.run([sys.executable, "-c", code, json.dumps(BASE_SEED + extra, ensure_ascii=False)],
                       text=True, encoding="utf-8", capture_output=True, env=env)
    if p.returncode != 0:
        raise RuntimeError(f"seed failed: {p.stderr[-600:]}")


def run_py_child(db_path):
    env = dict(os.environ)
    env["MAGIC_VIDEO_DATA_DIR"] = db_path
    code = GUARD_CODE + (
        "import json,sys;"
        "sys.path.insert(0, " + repr(ROOT) + ");"
        "from app import api as m;"
        "api=m.Api();"
        "r=api.sync_watched_from_history();"
        "print(json.dumps(r,ensure_ascii=False,default=str))"
    )
    p = subprocess.run([sys.executable, "-c", code], text=True, encoding="utf-8",
                       capture_output=True, env=env)
    if p.returncode != 0:
        return {"exc": p.stderr[-300:]}
    try:
        return json.loads(p.stdout.strip().splitlines()[-1])
    except Exception:
        return {"raw": p.stdout[-300:]}


def main():
    bad = 0
    for ci, extra in enumerate(SCENARIOS):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        seed(py_db, extra)
        py_val = run_py_child(py_db)
        py_rows = sqlite3.connect(os.path.join(py_db, "library.db")).execute(CHECK).fetchall()

        seed(rs_db, extra)
        env = dict(os.environ)
        env["MAGIC_VIDEO_DATA_DIR"] = rs_db
        proc = subprocess.run([EXE, "--api-parity"],
                              input=json.dumps({"name": "sync_watched_from_history", "args": []}) + "\n",
                              text=True, encoding="utf-8", capture_output=True, env=env)
        if proc.returncode != 0 or not proc.stdout.strip():
            print(f"FAIL {ci}: rust exe error {proc.stderr[-400:]}")
            bad += 1
            continue
        rs_val = json.loads(proc.stdout).get("value")
        rs_rows = sqlite3.connect(os.path.join(rs_db, "library.db")).execute(CHECK).fetchall()
        if py_val != rs_val or py_rows != rs_rows:
            bad += 1
            print(f"MISMATCH scenario {ci}:\n  py={py_val} rows={py_rows}\n  rs={rs_val} rows={rs_rows}")
    print(f"api sync parity: {len(SCENARIOS)-bad}/{len(SCENARIOS)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
