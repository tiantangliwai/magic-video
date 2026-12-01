"""Everything 两方法 parity：Python Api vs Rust dispatch（双隔离库）。

es.exe / HTTP 通道依赖真实外部程序与网络，本脚本只覆盖离线可达分支：
- capabilities（设置 + 文件存在性，两边都指向不存在的默认路径）
- everything_search 空关键词
- everything_search 关键词命中/未命中媒体库（未配置 es/HTTP → library 降级）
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

BASE = str(guard(os.path.join(ROOT, "data", "_api_everything_parity")))
GUARD_CODE = (
    "import os,sys;"
    f"sys.path.insert(0, {PARITY_DIR!r});"
    "from _guard import guard;guard(os.environ['MAGIC_VIDEO_DATA_DIR']);"
)
_RUN = uuid.uuid4().hex[:8]
EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")

# 两边都指向不存在的路径，确保走 library 降级
ES_PATH = os.path.join(BASE, f"no-es-{_RUN}.exe")
APP_PATH = os.path.join(BASE, f"no-everything-{_RUN}.exe")
SEED_SQL = [
    ("INSERT INTO directories(id,path,enabled) VALUES (1,?,1)", [os.path.join(BASE, "videos")]),
    ("INSERT INTO media_files(id,path,filename,title_raw,title_cn,dir_id,size,status) VALUES (1,?,'葬送的芙莉莲01.mkv','葬送的芙莉莲','葬送的芙莉莲',1,1000,'new')",
     [os.path.join(BASE, "videos", "葬送的芙莉莲01.mkv")]),
    ("INSERT INTO media_files(id,path,filename,title_raw,dir_id,size,status) VALUES (2,?,'_other.mp4','other',1,2000,'new')",
     [os.path.join(BASE, "videos", "_other.mp4")]),
    ("INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES (?,?,datetime('now','localtime'))", ["everything_es_path", ES_PATH]),
    ("INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES (?,?,datetime('now','localtime'))", ["everything_http_url", ""]),
    ("INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES (?,?,datetime('now','localtime'))", ["everything_app_path", APP_PATH]),
]
CASES = [
    ("everything_capabilities", []),
    ("everything_search", [""]),
    ("everything_search", ["芙莉莲", 200]),
    ("everything_search", ["不存在", 200]),
    ("everything_search", ["_", 200]),  # LIKE 转义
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


def norm(v, db=None):
    if isinstance(v, dict):
        return {k: norm(x, db) for k, x in v.items()}
    if isinstance(v, list):
        return [norm(x, db) for x in v]
    if isinstance(v, str) and db and db in v:
        return v.replace(db, "<DATA>")
    return v


def main():
    bad = 0
    for ci, (name, args) in enumerate(CASES):
        py_db = os.path.join(BASE, f"py_{_RUN}_{ci}")
        rs_db = os.path.join(BASE, f"rs_{_RUN}_{ci}")
        seed(py_db)
        py_val = norm(run_py_child(py_db, name, args), py_db)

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
        if py_val != rs_val:
            bad += 1
            if bad <= 12:
                pv = json.dumps(py_val, ensure_ascii=False, sort_keys=True)
                rv = json.dumps(rs_val, ensure_ascii=False, sort_keys=True)
                print(f"MISMATCH {name} {args}:")
                for i, (a, b) in enumerate(zip(pv, rv)):
                    if a != b:
                        print(f"  first diff @{i}: py={pv[max(0,i-60):i+120]!r} rs={rv[max(0,i-60):i+120]!r}")
                        break
                else:
                    print(f"  prefix same, lengths py={len(pv)} rs={len(rv)}; py_tail={pv[-200:]!r} rs_tail={rv[-200:]!r}")
    print(f"api everything parity: {len(CASES)-bad}/{len(CASES)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
