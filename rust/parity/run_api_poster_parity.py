"""剧集墙 get_poster_wall parity（Step 2）：Python Api vs Rust dispatch。

只覆盖「本地作品卡 + 季卡」聚合路径：
- 不设封面（两边 covers 空、cover_status 默认值）
- 不含 watched-only 合成卡（Step 3）
- 用唯一 data_dir + 唯一关键词绕开 Python 的双层缓存

对比 cards / season_cards 全部字段 + 计数。
"""
import json
import os
import subprocess
import sys
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PARITY_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, PARITY_DIR)
from _guard import guard  # noqa: E402

BASE = str(guard(os.path.join(ROOT, "data", "_api_poster_parity")))
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
_RUN = uuid.uuid4().hex[:8]
EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")
# 唯一标题让两边树分组一致，同时绕开缓存
TITLE = f"测试作品{_RUN[:6]}"

SEED_SQL = [
    ("INSERT INTO directories(id,path,enabled) VALUES (1,?,1)", [os.path.join(BASE, f"videos_{_RUN}")]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_cn,dir_id,size,status,season_no,episode_no) VALUES (1,?,'ep01.mkv',?,?,1,1000,'new',1,1)",
     [os.path.join(BASE, f"videos_{_RUN}", "ep01.mkv"), TITLE, TITLE]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_cn,dir_id,size,status,season_no,episode_no) VALUES (2,?,'ep02.mkv',?,?,1,2000,'new',1,2)",
     [os.path.join(BASE, f"videos_{_RUN}", "ep02.mkv"), TITLE, TITLE]),
    ("INSERT INTO watch_progress(file_id,position_ms,completed) VALUES (1,60000,0)", []),
]

CASES = [
    [{"source": "local"}],
    [{"source": "local", "keyword": TITLE}],
    [{"source": "local", "keyword": "绝不存在"}],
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


def run_py_child(db_path, args):
    env = dict(os.environ)
    env["MAGIC_VIDEO_DATA_DIR"] = db_path
    code = GUARD_CODE + (
        "import json,sys;"
        "sys.path.insert(0, " + repr(ROOT) + ");"
        "from app import api as m;"
        "api=m.Api();"
        "r=api.get_poster_wall(*json.loads(sys.argv[1]));"
        "print(json.dumps(r,ensure_ascii=False,default=str))"
    )
    p = subprocess.run([sys.executable, "-c", code, json.dumps(args, ensure_ascii=False)],
                       text=True, encoding="utf-8", capture_output=True, env=env)
    if p.returncode != 0:
        return {"exc": p.stderr[-400:]}
    try:
        return json.loads(p.stdout.strip().splitlines()[-1])
    except Exception:
        return {"raw": p.stdout[-300:]}


def strip_unstable(v):
    """Step 2 只比 cards/season_cards/计数；covers 与 cover_status 暂不比。"""
    return {
        "ok": v.get("ok"),
        "cards": [{k: x.get(k) for k in ("title", "search_keyword", "file_count", "watched_count",
                   "playing_count", "next_file_id", "season_count", "seasons", "sub", "group_id",
                   "work_key", "all_done", "watch_state", "watched_listed", "removable_count")}
                  for x in v.get("cards", [])],
        "total": v.get("total"), "shown": v.get("shown"),
        "season_cards": [{k: x.get(k) for k in ("title", "work_title", "search_keyword", "file_count",
                          "watched_count", "playing_count", "next_file_id", "season_no", "season_count",
                          "seasons", "sub", "group_id", "work_key", "all_done", "watch_state",
                          "watched_listed", "removable_count")}
                         for x in v.get("season_cards", [])],
        "season_total": v.get("season_total"),
    }


def main():
    bad = 0
    for ci, args in enumerate(CASES):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        seed(py_db)
        py_val = strip_unstable(run_py_child(py_db, args))

        seed(rs_db)
        env = dict(os.environ)
        env["MAGIC_VIDEO_DATA_DIR"] = rs_db
        proc = subprocess.run([EXE, "--api-parity"],
                              input=json.dumps({"name": "get_poster_wall", "args": args}, ensure_ascii=False) + "\n",
                              text=True, encoding="utf-8", capture_output=True, env=env)
        if proc.returncode != 0 or not proc.stdout.strip():
            print(f"FAIL: rust exe error {proc.stderr[-400:]}")
            bad += 1
            continue
        rs_val = strip_unstable(json.loads(proc.stdout).get("value", {}))

        if py_val != rs_val:
            bad += 1
            if bad <= 5:
                pv = json.dumps(py_val, ensure_ascii=False, sort_keys=True)
                rv = json.dumps(rs_val, ensure_ascii=False, sort_keys=True)
                print(f"MISMATCH case {ci} {args}:")
                for i, (a, b) in enumerate(zip(pv, rv)):
                    if a != b:
                        print(f"  diff @{i}: py={pv[max(0,i-80):i+160]!r} rs={rv[max(0,i-80):i+160]!r}")
                        break
                else:
                    print(f"  prefix same, len py={len(pv)} rs={len(rv)}; tail py={pv[-200:]!r} rs={rv[-200:]!r}")
    print(f"api poster parity: {len(CASES)-bad}/{len(CASES)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
