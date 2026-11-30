"""magic-core 跨语言 parity 对拍：Python (scanner/importer) vs Rust CLI。

输入样本来自 tests/test_scanner.py / test_importer.py / test_importer_realworld.py /
test_release_title.py / test_watched_cleanup.py 的真实用例 + 随机模糊脏输入。
逐条 diff，全部一致退出码 0。不碰真实库。
"""
from __future__ import annotations

import json
import random
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import importer, scanner  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "core_parity_cli.exe"
if not CLI.exists():
    print(f"ERROR: 未找到 {CLI}，请先 cargo build -p magic-core --bin core_parity_cli")
    sys.exit(2)

# ---- 样本集 ----
FILENAMES = [
    "[Nekomoe kissaten&LoliHouse] Sono Bisque Doll wa Koi wo Suru - 02 [WebRip 1080p HEVC-10bit AAC ASSx2].mkv",
    "Spy.x.Family.S01E02.1080p.WEB-DL.mkv",
    "Your.Name.(2016).[1080p].mkv",
    "[Group] 葬送的芙莉莲 第03话 [1080p].mkv",
    "Frieren - EP12.mkv",
    "[Group] Sono Bisque Doll wa Koi wo Suru Season 2 - 05.mkv",
    "Violet Evergarden (2020) [BDRip].mkv",
    "[Group] Frieren S01E03 [1080p]{tmdb-209867}.mkv",
    "Some.Show.S02E05.[tvdbid-345678].mkv",
    "Show.Name.{tmdb-}.S01E01.mkv",
    "Frieren - 01.mkv",
    "某某番 第2季 - 05.mkv",
    "Show.1x01.1080p.mkv",
    "Show.[01].mkv",
    "Show.01-02.mkv",
    "Show Season 2 - 05.mkv",
    "Show.S01E02.mkv",
    "[DBD-Raws][Kimi no Koto ga Dai Dai Dai Dai Daisuki na 100-nin no Kanojo S2][07][1080P][BDRip][HEVC-10bit][FLAC].mkv",
    "Show - 05 - 1080p.mkv",
    "Anna.Directors.Cut.E01.2022.mkv",
    "Show.E08.1080p.mkv",
    "Show_05_[1080p].mkv",
    "1.36G.mkv",
    "[爱的躯壳].La.Belle.1080p.mkv",
    "", "   ", ".mkv", "no_extension",
]

LINES = [
    "进击的巨人", "", "   ", "# 注释", "// 注释",
    "更衣人偶坠入爱河 S2 01-12", "Attack on Titan 第1季 1-25集",
    "葬送のフリーレン 第2期", "葬送的芙莉莲,1,1,28", "Frieren,1,28",
    "SPY x FAMILY,2", "Bocchi the Rock\t1\t1\t12",
    "Totally Unknown Show XYZ 2099", "进击的巨人 (2013) 1-25",
    "某作品 12-01", "孤独摇滚 第08话", "魔王2099", "斯巴达300勇士",
    "29岁单身冒险者的日常", "月光下的异世界之旅 第二季", "我独自升级一二季",
    "《某科学的超电磁炮》第一季（24集）：独立日常篇，完善角色设定，建议先看。（完）",
    "《某科学的一方通行》（可选）：外传性质，非核心主线，随时可看。",
    "CLANNAD", "S1 （完）", "S2 - （完）", "剧场版 - 侦查任务- （完）",
    "出包王女", "S4 Trouble Darkness 2nd - 完",
    "最后可以再拜托您一件事吗 S1", "大学生篇有哪些新作", "EVA四部曲",
    "序 - 完", "破 - 完", "Q - 完", "终- 完",
    "零之魔使", "第一季：《零之使魔》（2006 年，13 集）。 - 完",
    "间谍过家家", "间谍过家家 第二季",
    "关于我转生变成史莱姆这档事 S1 S2 S3", "我推的孩子S1 S2 S3",
    "地下城邂逅是否搞错了什么 S1 S2 S3 S4 S5",
    "《某作品》（2007 年, 12 集）",
    "\u200c第二季\u200c：《零之使魔～双月的骑士～》（2007 年，12 集）。 - 完",
    "TV动画《兔女郎学姐》\u200c：改编自小说第 卷，是系列的开篇之作 。（完）",
    "《魔法禁书目录 剧场版：恩底弥翁的奇迹》\u200c（可选）：独立故事，不影响主线。（完）",
]

TEXTS = [
    "进击的巨人\n进击的巨人\n# 注释\n孤独摇滚",
    "怪兽8号\nS1 （完）\nS2 - （完）\n剧场版 - 侦查任务- （完）",
    "CLANNAD\nS1 （完）\nAfter Story （完）\n剧场版   （完）",
    "关于我转生变成史莱姆这档事 S1 S2 S3",
    "间谍过家家\n间谍过家家 第二季\n间谍过家家",
    "最后可以再拜托您一件事吗 S1\n大学生篇有哪些新作\nEVA四部曲\n序 - 完\n破 - 完\nQ - 完\n终- 完",
    "零之魔使\n第一季：《零之使魔》（2006 年，13 集）。 - 完",
    "S1 - 完\nS2 - 完\nS3 - 完\nS4 - 完",
    "\u200c第二季\u200c：《零之使魔～双月的骑士～》（2007 年，12 集）。 - 完",
]

TITLES_FOR_WT = [
    ("[DBD-Raws][家里蹲吸血姬的苦闷][06][1080P][BDRip][HEVC-10bit][FLAC].mkv", None),
    ("[DBD-Raws][片名][01][1080P].mkv", 3),
    ("[DBD-Raws][片名][01-12TV全集][1080P].mkv", None),
    ("Show Movie.mkv", None),
    ("[字幕组][某番名][12][1080P]", None),
    ("更衣人偶坠入爱河第二季", None),
    ("Kaichou wa Maid-sama! 02", 2),
    ("魔王2099", None),
    ("[爱的躯壳].La.Belle.1080p", None),
    ("", None), (None, None),
]

NORMALIZE_TITLES = [
    "  A  B （2020） ", "零之使魔～双月的骑士～", "进击的巨人", "《A》(2013)",
    "- 完", "1~12 集", "【测试】\\(\u200b", None, "",
]

SEASON_KEYS = [None, "", "abc", "0", "1", "2", " 3 ", "1.9", "十", "１２"]

def build_cases():
    cases = []
    for f in FILENAMES:
        cases.append(("parse_filename", [f]))
    for s in LINES:
        cases.append(("normalize_title", [s]))
        cases.append(("clean_line", [s]))
        cases.append(("clean_watched_title", [s]))
        cases.append(("season_tokens", [s]))
        cases.append(("parse_line", [s]))
    for t in TEXTS:
        cases.append(("parse_text", [t]))
    for title, ep in TITLES_FOR_WT:
        cases.append(("work_title_from_filename", [title, ep]))
        cases.append(("episode_from_filename", [title, ep]))
    for s in SEASON_KEYS:
        cases.append(("season_key", [s]))
        cases.append(("sync_key", ["  Work A  ", s]))
    for path, prefix in [
        ("D:\\Anime\\Show\\01.mkv", "D:\\Anime"),
        ("D:/ANIME/show/01.mkv", "d:\\anime"),
        ("C:\\Other\\x.mkv", "D:\\Anime"),
        ("D:\\Anime2\\x.mkv", "D:\\Anime"),
        ("", "D:\\Anime"), ("D:\\Anime\\x.mkv", ""),
    ]:
        cases.append(("under_prefix", [path, prefix]))
    # 随机模糊（固定种子）
    rng = random.Random(20261130)
    alpha = "abcXYZ0123 -_·：:，,。《》（）[]（）#...第四季第话集完可选\n\t～~\u200b\u3000中文番剧学徒"
    for _ in range(120):
        s = "".join(rng.choice(alpha) for _ in range(rng.randint(0, 30)))
        cases.append(("normalize_title", [s]))
        cases.append(("clean_line", [s]))
        cases.append(("clean_watched_title", [s]))
        cases.append(("season_tokens", [s]))
        cases.append(("parse_line", [s]))
    for _ in range(40):
        s = "".join(rng.choice(alpha) for _ in range(rng.randint(0, 25)))
        cases.append(("parse_text", [s]))
    return cases

OPS = {
    "parse_filename": lambda a: scanner.parse_filename(a[0] or ""),
    "normalize_title": lambda a: importer.normalize_title(a[0]),
    "clean_line": lambda a: importer.clean_line(a[0]),
    "clean_watched_title": lambda a: importer.clean_watched_title(a[0]),
    "season_tokens": lambda a: {"seasons": importer._season_tokens(a[0] or "")[0],
                                "rest": importer._season_tokens(a[0] or "")[1]},
    "season_key": lambda a: importer._season_key(a[0]),
    "sync_key": lambda a: importer._sync_key(a[0], a[1]),
    "work_title_from_filename": lambda a: importer.work_title_from_filename(a[0], a[1]),
    "episode_from_filename": lambda a: importer.episode_from_filename(a[0], a[1]),
    "parse_line": lambda a: importer.parse_line(a[0]),
    "parse_text": lambda a: importer.parse_text(a[0]),
    "under_prefix": lambda a: scanner._under_prefix(a[0], a[1]),
}

def to_jsonable(v):
    return json.loads(json.dumps(v, ensure_ascii=False, default=str))

def close(a, b):
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= 1e-9
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(close(x, y) for x, y in zip(a, b))
    return a == b

def main():
    cases = build_cases()
    payload = "".join(json.dumps({"op": op, "args": args}, ensure_ascii=False) + "\n"
                      for op, args in cases)
    proc = subprocess.run([str(CLI)], input=payload, capture_output=True, text=True,
                          encoding="utf-8", timeout=180)
    if proc.returncode != 0:
        print("Rust CLI 失败:", proc.stderr[:2000]); sys.exit(2)
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    if len(lines) != len(cases):
        print(f"行数不匹配: 期望 {len(cases)}, 实际 {len(lines)}"); sys.exit(2)

    mismatches = []
    for (op, args), line in zip(cases, lines):
        rust = json.loads(line).get("result")
        py = to_jsonable(OPS[op](args))
        if not close(py, rust):
            mismatches.append({"op": op, "args": args, "python": py, "rust": rust})

    print(f"magic-core parity 用例总数: {len(cases)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        print("\n=== 前 30 条不一致 ===")
        for m in mismatches[:30]:
            print(json.dumps(m, ensure_ascii=False))
        sys.exit(1)
    print("ALL_CORE_PARITY_OK")

if __name__ == "__main__":
    main()
