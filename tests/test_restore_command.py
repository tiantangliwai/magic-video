"""数据恢复工具契约：从 11/19 备份恢复被污染的真实库业务表。

只做静态检查，绝不连接真实库（python 侧 db_guard 也会强拦）。
"""
from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class RestoreCommandTests(unittest.TestCase):
    def setUp(self):
        self.text = (ROOT / "scripts" / "restore.mjs").read_text(encoding="utf-8")

    def test_restores_exactly_the_five_polluted_tables(self):
        for table in (
            "watched_list", "media_files", "watch_progress",
            "watch_sessions", "directories",
        ):
            self.assertIn(f'"{table}"', self.text, f"缺少恢复表：{table}")
        # 恢复清单必须恰好是这五张表，不能带上较新的 watchlist/settings/name_alias
        table_line = next(
            line for line in self.text.splitlines() if line.startswith("const TABLES =")
        )
        for table in ("watchlist", "settings", "name_alias"):
            self.assertNotIn(table, table_line, f"恢复范围不应包含 {table}")
        self.assertIn("readonly: dryRun", self.text)

    def test_has_dry_run_and_transaction(self):
        self.assertIn('process.argv.includes("--dry-run")', self.text)
        self.assertIn("BEGIN IMMEDIATE", self.text)
        self.assertIn("COMMIT", self.text)
        self.assertIn("ROLLBACK", self.text)

    def test_points_at_the_1119_backup(self):
        self.assertIn("library.db.bak-20261119-112612", self.text)
        self.assertIn("D:/magicvideo/library.db", self.text)

    def test_checks_column_schema_before_write(self):
        self.assertIn("列结构不一致", self.text)
        self.assertIn("PRAGMA table_info", self.text)
        self.assertIn("written !== srcCount", self.text)


if __name__ == "__main__":
    unittest.main()
