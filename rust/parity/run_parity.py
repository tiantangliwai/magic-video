"""跨语言 parity 对拍驱动：app/textmatch.py (Python) vs magic-text (Rust)。

运行方式：
    python rust/parity/run_parity.py

流程：
1. 导入真实 app.textmatch 实现（这是基准）
2. 构造输入集（来自 tests/test_watchlist.py 的真实样本 + 边界脏输入 + 随机模糊）
3. 批量喂给 Python 实现与 Rust parity-cli
4. 逐条 diff，浮点用 1e-9 容差
5. 输出不一致清单；全部一致则退出码 0

注意：本脚本不碰真实数据库，不修改任何业务代码。
"""
from __future__ import annotations

import json
import os
import random
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import textmatch  # noqa: E402 真实 Python 实现，作为 golden 基准

CLI = ROOT / "rust" / "target" / "debug" / "parity-cli.exe"
if not CLI.exists():
    print(f"ERROR: 未找到 {CLI}，请先 cargo build --bin parity-cli")
    sys.exit(2)

# ---------------------------------------------------------------------------
# 输入集
# ---------------------------------------------------------------------------
QUERY_TITLES = [
    "电影名《分裂》主演：詹姆斯·麦卡沃伊",
    "物语系列 2nd Season（2013 年）：包含猫物语（白）",
    "租借女友 s1-6",
    "Re：Zero s4 part2",
    "间谍过家家 第二季",
    "更衣人偶坠入爱河",
    "番名：实况主的逃脱游戏",
    "Inside...#VinlandSAGA#冰海战记",
    "2.5次元的诱惑",
    "22/7那一天的她们",
    "葬送的芙莉莲 第二季",
    "Nagasarete Airantou 蓝兰岛漂流记 01",
    "[Group] Show - 12",
    "第 08 集",
    "CLANNAD",
    "怪兽8号",
    "10天的爱人 10-Day Lover2023",
    "My DressUp Darling KKTV AAC2 0 -BlackTV",
    "1.36G",
    "[爱的躯壳].La.Belle...",
    "XKSub 5Hanayome",
    "",
    "   ",
    "\u200b- 完 ",
    "  2. 剧场版《亲爱好朋友》：说明",
]

CLEAN_TITLES = [
    "\u200b- 完 ",
    "  2. 剧场版《亲爱好朋友》：说明",
    "  番名：实况主的逃脱游戏  ",
    "\u3000全角空格\u3000",
    "-_.·:：,，.。!！?？、~～#首尾标点-",
    "",
    "1. 数字编号",
    "2.5次元的诱惑",
]

NORMALIZE_INPUTS = [
    "ABC", "A", "abc123", "ＡＢＣ", "Re：Zero", "中文 空格", "\u200b零\u200f宽\ufeff",
    "", None, "HELLO-WORLD_测试", "Кириллица", "nana", "１２３",
]

RELEASE_INPUTS = [
    "My DressUp Darling KKTV AAC2 0 -BlackTV",
    "1080p HEVC", "[组名] 作品名", "KKTV", " normal title ", "",
    "XKSub 5Hanayome", "word word word word 2020", "葬送的芙莉莲",
]

SCORE_PAIRS = [
    ("葬送的芙莉莲 第二季", "葬送的芙莉莲"),
    ("完全不相干的作品", "不存在的番剧"),
    ("间谍过家家", "间谍过家家"),
    ("进击的巨人 最终季", "葬送的芙莉莲"),
    ("零之使魔", "零之使魔"),
    ("会长是女仆大人", "会长大人是女仆"),
    ("abc", "xyz"),
    ("", "abc"),
    ("相同字符串", "相同字符串"),
]

LOOSE_PAIRS = [
    ("会长大人是女仆", textmatch.normalize("[SAIO-Raws] 会长是女仆大人Kaichou wa Maid-sama! [BD 1920x1080 HEVC-10bit OPUS]")),
    ("nana", textmatch.normalize("Melody Marks Loves When People Watch Her")),
    ("安娜", textmatch.normalize("安娜2022 全6集 简繁英字幕")),
    ("女朋友的朋友", textmatch.normalize("我的女友的妹妹的朋友")),
    ("魔法少女奈叶vivid", textmatch.normalize("魔法少女奈叶vividstrike")),
]

LOCAL_HIT_CASES = [
    ("somehaystack", ["ab"]),
    ("xx目标作品xx", ["目标作品"]),
    (textmatch.normalize("石纪元 - 01"), ["石纪元"]),
    ("", ["abc"]),
]


def python_result(op: str, args: list) -> object:
    """用真实 Python 实现算出结果（golden）"""
    if op == "normalize":
        return textmatch.normalize(args[0])
    if op == "clean_title":
        return textmatch.clean_title(args[0])
    if op == "looks_like_release":
        return textmatch.looks_like_release(args[0])
    if op == "query_variants":
        return textmatch.query_variants(args[0], args[1])
    if op == "loose_title_hit":
        return textmatch.loose_title_hit(args[0], args[1])
    if op == "match_score":
        return textmatch.match_score(args[0], args[1])
    if op == "local_hit":
        return textmatch.local_hit(args[0], args[1])
    raise ValueError(f"unknown op: {op}")


def build_cases() -> list[tuple[str, list]]:
    cases: list[tuple[str, list]] = []
    for t in QUERY_TITLES:
        cases.append(("normalize", [t]))
        for lim in (1, 6):
            cases.append(("query_variants", [t, lim]))
    for t in CLEAN_TITLES:
        cases.append(("clean_title", [t]))
    for t in NORMALIZE_INPUTS:
        cases.append(("normalize", [t]))
    for t in RELEASE_INPUTS:
        cases.append(("looks_like_release", [t]))
    for a, b in SCORE_PAIRS:
        cases.append(("match_score", [a, b]))
    for a, b in LOOSE_PAIRS:
        cases.append(("loose_title_hit", [a, b]))
    for hay, variants in LOCAL_HIT_CASES:
        cases.append(("local_hit", [hay, variants]))

    # 随机模糊对拍（固定种子，可复现）
    rng = random.Random(20261129)
    alphabet = "abcXYZ0123 -_·：:，,。《》[]（）#...\u200b\u3000中文番剧学徒"
    for _ in range(300):
        s = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 25)))
        cases.append(("normalize", [s]))
        cases.append(("clean_title", [s]))
        cases.append(("query_variants", [s, 6]))
    for _ in range(200):
        a = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 18)))
        b = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 18)))
        cases.append(("match_score", [a, b]))
        cases.append(("loose_title_hit", [a, b]))
    return cases


def close_enough(a, b) -> bool:
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= 1e-9
    return a == b


def main():
    cases = build_cases()
    payload = "".join(
        json.dumps({"op": op, "args": args}, ensure_ascii=False) + "\n"
        for op, args in cases
    )
    proc = subprocess.run(
        [str(CLI)],
        input=payload,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
    )
    if proc.returncode != 0:
        print("Rust CLI 运行失败:", proc.stderr[:2000])
        sys.exit(2)
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    if len(lines) != len(cases):
        print(f"输出行数不匹配: 期望 {len(cases)}, 实际 {len(lines)}")
        sys.exit(2)

    mismatches = []
    for (op, args), line in zip(cases, lines):
        rust = json.loads(line)["result"]
        py = python_result(op, args)
        if not close_enough(py, rust):
            mismatches.append({"op": op, "args": args, "python": py, "rust": rust})

    print(f"parity 用例总数: {len(cases)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        print("\n=== 前 25 条不一致 ===")
        for m in mismatches[:25]:
            print(json.dumps(m, ensure_ascii=False))
        sys.exit(1)
    print("\nALL_PARITY_OK")


if __name__ == "__main__":
    main()
