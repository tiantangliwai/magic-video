"""守护进程无控制台契约：release GUI 子系统 + 日志落文件 + spawn 不弹窗。"""
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class NoConsoleDaemonTests(unittest.TestCase):
    def test_release_build_is_gui_subsystem(self):
        main = read("rust/crates/magic-app/src/main.rs")
        # crate 根属性：release 无控制台，dev 保留控制台供 --dump-bridge 诊断。
        self.assertIn(
            '#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]',
            main,
        )
        cargo = read("rust/crates/magic-app/Cargo.toml")
        self.assertNotIn("windows_subsystem", cargo)

    def test_daemon_logs_to_file_not_stderr(self):
        main = read("rust/crates/magic-app/src/main.rs")
        self.assertIn('logs.join("daemon.log")', main)
        self.assertIn('daemon_log(&format!("[daemon] watcher 启动', main)
        self.assertIn('daemon_log("[daemon] watcher 退出")', main)
        self.assertNotIn('eprintln!("[daemon]', main)

    def test_daemon_spawn_does_not_show_console(self):
        api = read("rust/crates/magic-app/src/api.rs")
        self.assertIn("use std::os::windows::process::CommandExt;", api)
        self.assertIn("const CREATE_NO_WINDOW: u32 = 0x0800_0000;", api)
        self.assertEqual(api.count("cmd.creation_flags(CREATE_NO_WINDOW);"), 2)
        self.assertNotIn('std::process::Command::new(exe).arg("--daemon").spawn()', api)


if __name__ == "__main__":
    unittest.main()
