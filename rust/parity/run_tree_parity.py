"""magic-tree 跨语言 parity：Python library_tree.build_tree vs Rust CLI。
用 test_media_tree 的真实行样本 + 脏目录样本，对比完整 JSON 树。不碰真实库。
"""
from __future__ import annotations

import json
import random
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import library_tree  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "tree_parity_cli.exe"
if not CLI.exists():
    print(f"ERROR: 未找到 {CLI}"); sys.exit(2)

def row(i, path, filename, **kw):
    d = {
        "id": i, "dir_id": 1, "path": path, "filename": filename,
        "size": 1000, "title_raw": filename, "title_guess": "", "title_cn": "",
        "match_by": "none", "season_no": None, "episode_no": None, "year": None,
        "status": "new", "deleted_at": None, "display_title": None,
        "position_ms": 0, "percent": 0, "completed": 0, "last_played_at": None,
    }
    d.update(kw)
    return d

# ---- 样本 ----
SERIES_ROWS = [
    row(1, "D:/Anime/Frieren/Frieren - 01.mkv", "Frieren - 01.mkv", season_no=1, episode_no=1, title_cn="葬送的芙莉莲", title_guess="Frieren"),
    row(2, "D:/Anime/Frieren/Frieren - 02.mkv", "Frieren - 02.mkv", season_no=1, episode_no=2, title_guess="Frieren"),
    row(3, "D:/Anime/Frieren/Season 2/Frieren - 03.mkv", "Frieren - 03.mkv", episode_no=3, title_guess="Frieren"),
    row(4, "D:/Anime/Frieren/Frieren Movie.mkv", "Frieren Movie.mkv", title_guess="Frieren Movie"),
    row(5, "D:/Anime/AOT/Attack on Titan - 01.mkv", "Attack on Titan - 01.mkv", episode_no=1, title_guess="Attack on Titan"),
]
DIRS = [{"path": "D:/Anime", "id": 1}]

RELEASE_ROWS = [
    row(1, "D:/A/[DBD-Raws][家里蹲吸血姬的苦闷][01-12TV全集][1080P][BDRip][HEVC-10bit][FLAC][MKV]/[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P].mkv",
        "[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P].mkv", title_guess="[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P]", title_cn="[DBD-Raws][家里蹲吸血姬的苦闷][01][1080P]"),
    row(2, "D:/A/[DBD-Raws][家里蹲吸血姬的苦闷][01-12TV全集][1080P][BDRip][HEVC-10bit][FLAC][MKV]/[DBD-Raws][家里蹲吸血姬的苦闷][02][1080P].mkv",
        "[DBD-Raws][家里蹲吸血姬的苦闷][02][1080P].mkv", title_guess="[DBD-Raws][家里蹲吸血姬的苦闷][02][1080P]", title_cn="[DBD-Raws][家里蹲吸血姬的苦闷][02][1080P]"),
    row(3, "D:/A/[DBD-Raws][家里蹲吸血姬的苦闷][01-12TV全集][1080P][BDRip][HEVC-10bit][FLAC][MKV]/[DBD-Raws][家里蹲吸血姬的苦闷][03][1080P].mkv",
        "[DBD-Raws][家里蹲吸血姬的苦闷][03][1080P].mkv", title_guess="[DBD-Raws][家里蹲吸血姬的苦闷][03][1080P]", title_cn="[DBD-Raws][家里蹲吸血姬的苦闷][03][1080P]"),
]

ANNA_ROWS = [
    row(i, "D:/A/【高清剧集网 www.BTHDTV.com】安娜[全6集][简繁英字幕].Anna.Directors.Cut.2022.WEB-DL.1080p/Anna.Directors.Cut.E%02d.2022.Amazon.WEB-DL.1080p.H264.mkv" % i,
        "Anna.Directors.Cut.E%02d.2022.Amazon.WEB-DL.1080p.H264.mkv" % i,
        title_guess="Anna.Directors.Cut.E%02d" % i, title_cn="Anna.Directors.Cut.E%02d" % i)
    for i in range(1, 9)
]

LOVE_ROWS = [
    row(1, "D:/A/Show/Show - 07 [BD].mkv", "Show - 07 [BD].mkv", season_no=2, episode_no=7, size=1000, title_guess="Show", title_cn="超超超超超喜欢你的100个女朋友"),
    row(2, "D:/A/Show/Show - 07 [WEB].mkv", "Show - 07 [WEB].mkv", season_no=2, episode_no=7, size=9999, title_guess="Show", title_cn="超超超超超喜欢你的100个女朋友"),
    row(3, "D:/A/Show/Show - 08.mkv", "Show - 08.mkv", season_no=2, episode_no=8, size=500, title_guess="Show", title_cn="超超超超超喜欢你的100个女朋友"),
]

ALL_DONE_ROWS = [
    row(1, "D:/a/Show - 01.mkv", "Show - 01.mkv", title_cn="测试作品", completed=1),
    row(2, "D:/a/Show - 02.mkv", "Show - 02.mkv", title_cn="测试作品", completed=1),
]

WATCH_ROWS = [
    row(1, "D:/Anime/Frieren/Frieren - 01.mkv", "Frieren - 01.mkv", season_no=1, episode_no=1, title_cn="葬送的芙莉莲", title_guess="Frieren", position_ms=60000, percent=25, completed=0, last_played_at="2026-11-15 09:00:00"),
    row(2, "D:/Anime/Frieren/Frieren - 02.mkv", "Frieren - 02.mkv", season_no=1, episode_no=2, title_cn="葬送的芙莉莲", title_guess="Frieren", percent=100, completed=1),
]

CASES = [
    ("series", [], []),
    ("series", SERIES_ROWS, DIRS),
    ("series", SERIES_ROWS, []),
    ("series", RELEASE_ROWS, []),
    ("series", ANNA_ROWS, []),
    ("series", LOVE_ROWS, []),
    ("series", ALL_DONE_ROWS, []),
    ("series", WATCH_ROWS, DIRS),
    ("folder", SERIES_ROWS, DIRS),
    ("folder", SERIES_ROWS, []),
    ("folder", ANNA_ROWS, []),
]

# 随机脏行
rng = random.Random(20261130)
alpha = "abcXYZ0123 -_·：:，,。《》（）[]（）#...第四季第话集完可选\n\t～~\u200b\u3000中文番剧学徒"
for _ in range(20):
    name = "".join(rng.choice(alpha) for _ in range(rng.randint(1, 20)))
    r = row(1, f"D:/X/{name}/{name} - 01.mkv", f"{name} - 01.mkv",
            season_no=rng.choice([None, 1, 2]), episode_no=rng.choice([None, 1, 2]),
            title_cn=rng.choice(["", name]), title_guess=name)
    CASES.append(("series", [r], []))
    CASES.append(("folder", [r], []))

def normalize(v):
    return json.loads(json.dumps(v, ensure_ascii=False, sort_keys=True, default=str))

def main():
    payload = "".join(json.dumps({"op": "build_tree", "mode": mode, "rows": rows,
                                  "directories": dirs, "labels": {}}, ensure_ascii=False) + "\n"
                      for mode, rows, dirs in CASES)
    proc = subprocess.run([str(CLI)], input=payload, capture_output=True, text=True,
                          encoding="utf-8", timeout=180)
    if proc.returncode != 0:
        print("Rust CLI 失败:", proc.stderr[:2000]); sys.exit(2)
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    if len(lines) != len(CASES):
        print(f"行数不匹配: {len(CASES)} vs {len(lines)}"); sys.exit(2)

    mismatches = []
    for (mode, rows, dirs), line in zip(CASES, lines):
        py = normalize(library_tree.build_tree(rows, mode, dirs, None))
        rs = normalize(json.loads(line)["result"])
        if py != rs:
            # 找第一处差异路径
            diff = None
            def walk(a, b, path=""):
                if diff: return
                if isinstance(a, dict) and isinstance(b, dict):
                    for k in set(a) | set(b):
                        if k not in a or k not in b: 
                            return f"{path}.{k}: 缺失"
                        walk(a[k], b[k], f"{path}.{k}")
                elif isinstance(a, list) and isinstance(b, list):
                    if len(a) != len(b): return f"{path}: len {len(a)} vs {len(b)}"
                    for i, (x, y) in enumerate(zip(a, b)): walk(x, y, f"{path}[{i}]")
                elif a != b:
                    return f"{path}: {a!r} vs {b!r}"
            diff = walk(py, rs, "")
            mismatches.append({"mode": mode, "rows": len(rows), "diff": diff,
                               "py": py, "rs": rs})

    print(f"magic-tree parity 用例总数: {len(CASES)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        for m in mismatches[:8]:
            print(f"\n--- mode={m['mode']} rows={m['rows']} diff={m['diff']} ---")
            print("PY:", json.dumps(m["py"], ensure_ascii=False)[:1500])
            print("RS:", json.dumps(m["rs"], ensure_ascii=False)[:1500])
        sys.exit(1)
    print("ALL_TREE_PARITY_OK")

if __name__ == "__main__":
    main()
