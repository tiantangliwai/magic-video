"""magic-metadata parity：Python metadata.py 纯函数 vs Rust CLI 逐条对拍。"""
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, ROOT)
os.environ.setdefault("MAGIC_VIDEO_DATA_DIR", os.path.join(ROOT, "data", "_parity_tmp"))

from app import db as _db  # noqa: E402
from app import metadata as m  # noqa: E402

_db.init_db()

CLI = os.path.join(ROOT, "rust", "target", "debug", "metadata_parity_cli.exe")

TITLES = [
    "", "葬送的芙莉莲", "葬送的芙莉莲 1080p 2023", "【葬送的芙莉莲】1080p 2023",
    "ＡＢＣ　def", "abc_def.v2", "哥布林杀手 S2", "哥布林杀手 Season 3",
    "哥布林杀手 第二季", "哥布林杀手 第2期", "Overlord 第二季", "无季 01",
    "进击的巨人 最终季", "进击的巨人 The Final Season", "SPY×FAMILY 间谍过家家",
    "葬送のフリーレン", "스파이 패밀리", "One Piece 1080p WEB-DL x264",
    "【字幕组】紫罗兰永恒花园 第 14 集 [1080P][HEVC]", "Natsume Yuujinchou Go",
    "Re:Zero kara Hajimeru Isekai Seikatsu 2nd Season", "2024 新番 测试",
    "鬼灭之刃 柱训练篇", "第 10 季 测试", "S1", "Season12", "第999季",
    "半天使降临到我身边 第二季", "咒术回战 怀玉·玉折篇",
]

# lookup 用的索引条目（keys 与 entry 字段对齐 Rust CLI 协议）
ITEMS = [
    {"title_cn": "哥布林杀手", "title_orig": "Goblin Slayer", "aliases": ["哥布林杀手 S2"],
     "bgm_id": 1, "season_no": 2, "source": "builtin",
     "keys": ["Goblin Slayer", "哥布林杀手", "哥布林杀手 S2"], "overwrite": False},
    {"title_cn": "葬送的芙莉莲", "title_orig": "Frieren", "aliases": [],
     "bgm_id": 2, "season_no": None, "source": "builtin",
     "keys": ["Frieren", "葬送的芙莉莲"], "overwrite": False},
]
LOOKUP_QUERIES = [
    ("Goblin Slayer", True), ("哥布林杀手", False), ("哥布林杀手 S2", False),
    ("哥布林杀手 第二季", False), ("Frieren", False), ("葬送的芙莉莲", False),
    ("不存在的作品", False),
]


def main():
    reqs = []
    expected = []
    for t in TITLES:
        for op in ("normalize", "strip_season", "season_hint", "has_cjk"):
            reqs.append({"op": op, "title": t})
            if op == "normalize":
                expected.append(m.normalize(t))
            elif op == "strip_season":
                expected.append(m.strip_season(t))
            elif op == "season_hint":
                expected.append(m.season_hint(t))
            else:
                import re
                expected.append(bool(re.search(r"[\u4e00-\u9fff]", t)))
    # 用 Python 的真实内置词典条目构造索引（两边 items 完全一致）
    m.rebuild_index()
    real_items = []
    seen = set()
    for e in m._INDEX.values():
        cn = e.get("title_cn") or ""
        if cn in seen:
            continue
        seen.add(cn)
        keys = [e.get("title_orig") or "", cn, *(e.get("aliases") or [])]
        real_items.append({
            "title_cn": cn, "title_orig": e.get("title_orig") or "",
            "aliases": e.get("aliases") or [], "bgm_id": e.get("bgm_id"),
            "season_no": e.get("season_no"), "source": e.get("source") or "",
            "keys": keys, "overwrite": False,
        })
    for q, exact in LOOKUP_QUERIES:
        reqs.append({"op": "lookup", "title": q, "items": real_items, "exact_only": exact})
        hit = m.lookup_local(q, exact_only=exact)
        expected.append(hit)

    proc = subprocess.run(
        [CLI], input="\n".join(json.dumps(r, ensure_ascii=False) for r in reqs) + "\n",
        text=True, encoding="utf-8", capture_output=True,
    )
    if proc.returncode != 0:
        print("CLI failed:", proc.stderr)
        return 1
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    if len(lines) != len(expected):
        print(f"count mismatch: got {len(lines)}, want {len(expected)}")
        return 1

    bad = 0
    for req, exp, line in zip(reqs, expected, lines):
        got = json.loads(line)
        if got != exp:
            bad += 1
            if bad <= 15:
                print(f"MISMATCH {req['op']} {req['title']!r}:\n  py={exp!r}\n  rs={got!r}")
    print(f"metadata parity: {len(expected) - bad}/{len(expected)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
