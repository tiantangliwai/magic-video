"""应用图标接入契约：窗口、任务栏、安装包与 Web 页必须同一套视觉。"""
import struct
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class AppIconContractTests(unittest.TestCase):
    def test_icon_files_exist(self):
        self.assertTrue((ROOT / "assets" / "brand" / "app-icon.png").is_file())
        ico = ROOT / "assets" / "brand" / "app-icon.ico"
        self.assertTrue(ico.is_file())
        header = ico.read_bytes()[:6]
        self.assertEqual(header[:4], b"\x00\x00\x01\x00")
        count = struct.unpack("<H", header[4:6])[0]
        widths = set()
        data = ico.read_bytes()
        for i in range(count):
            entry = data[6 + i * 16: 6 + (i + 1) * 16]
            widths.add(entry[0] or 256)
        self.assertTrue({16, 32, 48, 64, 128, 256}.issubset(widths), widths)

    def test_native_window_uses_embedded_icon(self):
        main = read("rust/crates/magic-app/src/main.rs")
        self.assertIn("app_window_icon()", main)
        self.assertIn(".with_window_icon(", main)
        self.assertIn('include_bytes!("../../../../assets/brand/app-icon.png")', main)

    def test_exe_resource_and_installer_use_icon(self):
        build = read("rust/crates/magic-app/build.rs")
        self.assertIn("app-icon.ico", build)
        self.assertIn("rustc-link-arg", build)
        wxs = read("installer/product.wxs")
        self.assertIn('<Icon Id="AppIconIco"', wxs)
        self.assertIn('Icon="AppIconIco"', wxs)
        self.assertIn('Value="AppIconIco"', wxs)
        # SourceDir 注入值无尾部分隔符，heat 生成的 File Source 也是 $(var.SourceDir)\...，
        # 手写 Icon 路径必须带前导反斜杠，否则拼成 rust-stageassets\... → LGHT0103 打包失败。
        self.assertIn('SourceFile="$(var.SourceDir)\\assets\\brand\\app-icon.ico"', wxs)
        dist = read("build_dist.py")
        self.assertIn('"assets" / "brand"', dist)

    def test_web_favicon_matches_brand(self):
        self.assertIn('rel="icon"', read("web/index.html"))
        # React 版 Vite 构建产物用绝对路径 /icon-192.png
        self.assertIn('href="/icon-192.png"', read("web/index.html"))

    def test_stage_prunes_stale_web_bundles(self):
        # web/ 是 vite emptyOutDir 整体重建的产物；暂存目录必须同步删除已不存在的
        # 旧 main-*.js，否则旧 bundle 残留进安装包（历史踩坑：两个 bundle 同包）。
        dist = read("build_dist.py")
        self.assertIn("def copy_tree(src: Path, dst: Path, prune: bool = False)", dist)
        self.assertIn('copy_tree(ROOT / "web", STAGE / "web", prune=True)', dist)
        self.assertIn("if prune and dst.is_dir()", dist)


if __name__ == "__main__":
    unittest.main()
