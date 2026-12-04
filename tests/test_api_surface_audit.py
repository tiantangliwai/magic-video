"""前端 API 调用面 vs Rust 实现面全量审计。

Rust 迁移期间最容易留下的坑：web/app.js 仍在 call('xxx')，但 Rust dispatch
没有对应分支，点按钮才报「未实现的方法：xxx」。这个测试把两侧差集冻结成清单：
修一个就从 KNOWN_MISSING 删一个，新增调用必须同时补 Rust 实现或显式登记。
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RUST_SRC = ROOT / "rust" / "crates" / "magic-app" / "src"


def frontend_calls() -> set[str]:
    js = (ROOT / "web" / "app.js").read_text(encoding="utf-8")
    names = set(re.findall(r"call\(\s*['\"]([A-Za-z0-9_]+)['\"]", js))
    names |= set(re.findall(r"\.api\.([A-Za-z0-9_]+)\(", js))
    # loadFileList() 里的动态 call(api, ...)：三个字面量分支手工计入。
    names |= {"get_media_files_page", "get_poster_wall", "get_media_tree"}
    return names


def rust_literals() -> set[str]:
    out: set[str] = set()
    for path in RUST_SRC.glob("*.rs"):
        out |= set(re.findall(r'"([A-Za-z0-9_]+)"', path.read_text(encoding="utf-8")))
    return out


# 尚未迁移到 Rust 的调用面。每修好一个，必须同步从这里删除。
KNOWN_MISSING = {
    "cancel_cover_fetch", "clear_subtitle", "close_panel", "delete_local_files",
    "export_nfo", "export_snapshot", "export_table", "find_subtitles",
    "import_alias_file", "obsidian_open_folder", "obsidian_sync", "open_panel",
    "open_snapshot_notes", "play_embedded", "play_embedded_path", "preview_import", "preview_import_file",
    "rematch_all", "rename_work", "scan_now", "select_subtitle",
    "start_cover_fetch", "web_search",
}


class ApiSurfaceAuditTests(unittest.TestCase):
    def test_frontend_calls_are_implemented_or_explicitly_tracked(self):
        missing = frontend_calls() - rust_literals()
        self.assertEqual(
            missing, KNOWN_MISSING,
            f"未登记的未实现调用：{sorted(missing - KNOWN_MISSING)}；"
            f"已修好却仍登记：{sorted(KNOWN_MISSING - missing)}",
        )

    def test_rename_entrypoint_is_implemented(self):
        # 用户实际报错的入口必须有 Rust 实现，不能再留在 KNOWN_MISSING。
        self.assertNotIn("update_watched", KNOWN_MISSING)
        self.assertIn("update_watched", rust_literals())


if __name__ == "__main__":
    unittest.main()
