"""把真实库只读快照复制成标准测试库 data/_test/library.db。

铁律（见 AGENTS.md / docs/TESTING.md）：
- 所有需要「真实数据形态」的测试、UI 检查、API parity 一律读 data/_test，
  绝不直接读 D:/magicvideo/library.db；
- 本脚本以 sqlite backup API 从正库读一致性快照，永远以 mode=ro 打开源库，
  不写正库一个字节；
- data/_test 位于 gitignore 的 data/ 下，不入库。

用法：
    python scripts/sync_test_db.py            # 同步数据库 + 封面
    python scripts/sync_test_db.py --db-only  # 只同步数据库
"""
from __future__ import annotations

import argparse
import shutil
import sqlite3
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REAL_DB = Path("D:/magicvideo")
TEST_DIR = ROOT / "data" / "_test"
TEST_DB = TEST_DIR / "library.db"


def sync_db() -> tuple[bool, dict[str, int]]:
    """只读快照复制到测试库；返回 (是否成功, 关键表行数)。"""
    source = REAL_DB / "library.db"
    if not source.is_file():
        return False, {}
    TEST_DIR.mkdir(parents=True, exist_ok=True)
    src = sqlite3.connect(f"file:{source.as_posix()}?mode=ro", uri=True)
    dst = sqlite3.connect(str(TEST_DB))
    counts: dict[str, int] = {}
    try:
        src.backup(dst)  # 一致性快照，源库被软件占用 / WAL 模式也安全
        for table in ("watched_list", "media_files", "watch_progress",
                      "watch_sessions", "directories", "watchlist", "settings"):
            try:
                counts[table] = dst.execute(f'SELECT COUNT(*) FROM "{table}"').fetchone()[0]
            except sqlite3.Error:
                counts[table] = 0
    finally:
        dst.close()
        src.close()
    return True, counts


def sync_covers() -> int:
    """复制真实库封面到测试库目录（不写安装目录）。返回复制数量。"""
    src = REAL_DB / "covers"
    dst = TEST_DIR / "covers"
    if not src.is_dir():
        return 0
    dst.mkdir(parents=True, exist_ok=True)
    n = 0
    for f in src.glob("*"):
        if f.is_file():
            shutil.copy2(f, dst / f.name)
            n += 1
    return n


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db-only", action="store_true", help="只同步数据库，不复制封面")
    args = ap.parse_args()

    ok, counts = sync_db()
    if not ok:
        print(f"[test-db] 真实库不存在：{REAL_DB / 'library.db'}，测试库未更新")
        return
    covers = 0 if args.db_only else sync_covers()
    print(f"[test-db] 只读快照 → {TEST_DB}")
    print("  " + "  ".join(f"{k}={v}" for k, v in counts.items()))
    print(f"  covers={covers}")


if __name__ == "__main__":
    main()
