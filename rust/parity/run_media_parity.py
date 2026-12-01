"""magic-media parity：Python covers.py 纯函数 vs Rust media_parity_cli。"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "rust" / "target" / "debug" / "media_parity_cli.exe"
sys.path.insert(0, str(ROOT))

from app import covers  # noqa: E402

TITLES = [
    "", "葬送的芙莉莲", "葬送的芙莉莲 01", "葬送的芙莉莲 第2季 01",
    "哥布林杀手 S2", "哥布林杀手 第二季", "哥布林杀手 · 第 2 季 - 03",
    "哥布林杀手 2nd Season", "  A  B\tC  ", "无季 01", "无季 EP3",
    "间谍过家家 第1季", "间谍过家家 S1", "某番 [12]", "某番 第12话",
    "进击的巨人 最终季", "泛式 第三季 05", "K", "破", "葬送のフリーレン S2",
    "ONE PIECE 1000", ".test.mkv", "魔法禁书目录 第3季", " vigilette 第二季",
]
CN = ["一", "二", "两", "三", "十", "十二", "二十", "25", "0", "", "abc"]

OPS = {
    "norm_key": covers._norm_key,
    "cover_key": covers.cover_key,
    "season_key": covers.season_key,
    "cache_filename": lambda t: Path(covers.cache_path(t)).name,
    "manual_filename": covers.manual_filename,
    "cn_number": lambda t: covers._cn_number(t),
}


def main():
    if not CLI.exists():
        print(f"CLI 不存在：{CLI}")
        sys.exit(2)
    reqs = []
    expected = []
    for op, fn in OPS.items():
        vals = CN if op == "cn_number" else TITLES
        for v in vals:
            reqs.append({"op": op, "title": v})
            expected.append(fn(v))
    proc = subprocess.run(
        [str(CLI)], input="\n".join(json.dumps(r, ensure_ascii=False) for r in reqs),
        text=True, capture_output=True, encoding="utf-8",
    )
    if proc.returncode != 0:
        print("CLI 失败:", proc.stderr)
        sys.exit(2)
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    assert len(lines) == len(reqs), f"行数不符 {len(lines)} vs {len(reqs)}"
    mismatches = []
    for req, want, line in zip(reqs, expected, lines):
        got = json.loads(line)
        if got != want:
            mismatches.append((req, want, got))
    print(f"magic-media parity 用例总数: {len(reqs)}")
    print(f"不一致数: {len(mismatches)}")
    for req, want, got in mismatches[:20]:
        print(f"  {req}: want={want!r} got={got!r}")
    if mismatches:
        sys.exit(1)
    print("ALL_MEDIA_PARITY_OK")


if __name__ == "__main__":
    main()
