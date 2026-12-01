"""Api 端到端 parity：Python Api vs Rust magic-app dispatch（隔离库）。
对第一批 12 个只读方法逐条对比返回体。
"""
import json
import os
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PARITY_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, PARITY_DIR)
from _guard import guard  # noqa: E402  必须在 import app.* 之前装硬闸

TESTDATA = str(guard(os.path.join(ROOT, "data", "_api_parity")))
sys.path.insert(0, ROOT)

if os.path.exists(TESTDATA):
    shutil.rmtree(TESTDATA)
os.makedirs(TESTDATA, exist_ok=True)

from app import db as _db  # noqa: E402
from app import api as api_mod  # noqa: E402

_db.init_db()
now = _db.now()
# 造最小数据：目录/媒体文件/进度/作品元数据/刮削缓存
_db.execute("INSERT INTO directories(id,path,file_count,enabled) VALUES (1,?,2,1)", ("D:/videos",))
_db.execute("INSERT INTO media_files(id,path,filename,title_raw,title_guess,title_cn,dir_id,size,status) VALUES (1,?,?,?,?,?,1,1000,'new')",
            ("D:/videos/a.mkv", "a.mkv", "A SHOW S01E01", "A SHOW", "A剧"))
_db.execute("INSERT INTO media_files(id,path,filename,title_raw,title_guess,dir_id,size,status) VALUES (2,?,?,?,?,1,2000,'new')",
            ("D:/videos/b.mkv", "b.mkv", "B SHOW S02E03", "B SHOW"))
_db.execute("INSERT INTO watch_progress(file_id,position_ms,duration_ms,completed,last_played_at) VALUES (1,60000,100000,0,?)", (now,))
_db.execute("INSERT INTO watch_sessions(file_id,started_at,ended_at) VALUES (1,?,?)", (now, now))
_db.execute("INSERT INTO subjects(title_cn,title_orig,bgm_id,season_no,verified) VALUES (?,?,?,?,1)", ("A剧", "A SHOW", 123, 1))
_db.execute("INSERT INTO scrape_cache(raw_title,status,title_cn,created_at) VALUES (?,'hit',?,?)", ("A SHOW", "A剧", now))
_db.set_setting("title_lang_pref", "cn")

EXE = os.path.join(ROOT, "rust", "target", "debug", "magic-video.exe")

CASES = [
    {"name": "get_stats", "args": []},
    {"name": "get_versions", "args": [1]},
    {"name": "get_versions", "args": [2]},
    {"name": "get_work_meta", "args": [[]]},
    {"name": "get_history", "args": [100]},
    {"name": "get_watch_stats", "args": [30]},
    {"name": "get_watch_calendar", "args": [""]},
    {"name": "get_episode_review", "args": [200]},
    {"name": "get_watched_list", "args": [500, ""]},
    {"name": "get_directories", "args": []},
    {"name": "scrape_cache_stats", "args": []},
    {"name": "get_media_files", "args": ["", 300]},
    {"name": "get_completed", "args": [50]},
    {"name": "get_continue_watching", "args": [50]},
    {"name": "get_media_files_page", "args": [{"page": 1, "page_size": 200}]},
    {"name": "get_media_tree", "args": [{"mode": "series"}]},
]


def norm(v):
    """归一化时间戳等易漂移字段（两边调用时刻不同）。"""
    if isinstance(v, dict):
        out = {}
        for k, x in v.items():
            if k in ("now", "generated_at", "elapsed_ms"):
                continue
            if k in ("since", "last_at", "last_played_at", "created_at") and isinstance(x, str):
                # 只比较日期+小时，容忍秒级漂移
                out[k] = x[:13]
            else:
                out[k] = norm(x)
        return out
    if isinstance(v, list):
        return [norm(x) for x in v]
    return v


def main():
    api = api_mod.Api()
    py_results = []
    for c in CASES:
        fn = getattr(api, c["name"])
        try:
            val = fn(*c["args"])
            py_results.append({"ok": True, "value": norm(val)})
        except Exception as exc:
            py_results.append({"ok": False, "error": type(exc).__name__})

    proc = subprocess.run(
        [EXE, "--api-parity"],
        input="\n".join(json.dumps(c, ensure_ascii=False) for c in CASES) + "\n",
        text=True, encoding="utf-8", capture_output=True, env=dict(os.environ),
    )
    if proc.returncode != 0:
        print("Rust exe failed:", proc.stderr[-2000:])
        return 1
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    if len(lines) != len(CASES):
        print(f"count mismatch: {len(lines)} vs {len(CASES)}; stderr={proc.stderr[-800:]}")
        return 1

    bad = 0
    for c, py, line in zip(CASES, py_results, lines):
        rs = json.loads(line)
        # 归一化 Rust 侧时间戳
        rs_norm = {"ok": rs.get("ok"), "value": norm(rs.get("value"))}
        if py != rs_norm:
            bad += 1
            if bad <= 12:
                print(f"MISMATCH {c['name']} {c['args']}:\n  py={json.dumps(py, ensure_ascii=False)[:400]}\n  rs={json.dumps(rs_norm, ensure_ascii=False)[:400]}")
    print(f"api parity: {len(CASES) - bad}/{len(CASES)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
