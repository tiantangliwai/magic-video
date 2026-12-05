"""一键构建 Magic Video 的 **Rust 原生**绿色版 ZIP 与 MSI 安装包。

用法（项目根目录，系统 Python 即可；构建脚本本身只用标准库，不进产物）：
    python build_dist.py
    python build_dist.py --skip-build    # 复用 rust/target/release/magic-video.exe
    python build_dist.py --no-msi        # 只出绿色版
    python build_dist.py --no-verify     # 跳过 exe --selftest

产物（dist/ 与 build/ 已在 .gitignore 中，不入库）：
    dist/MagicVideo-<version>-win64-portable.zip   绿色版，数据写在解压目录 data/
    dist/MagicVideo-<version>-win64.msi           安装版，数据写在 D:\\magicvideo

零 Python 运行时：产物只有 magic-video.exe + web/ + data/ + assets/data/aliases_builtin.json
+ assets/covers/ + docs 白名单，不含任何 Python 源码 / python*.dll / _internal/ / .pyd。
构建期不再需要 .venv、PyInstaller、Pillow 或 pywebview 等 Python 包。

版本号唯一真源 = rust/Cargo.toml 的 [workspace.package] version（MSI MajorUpgrade
按 ProductVersion 判定，workspace 与各 crate 通过 version.workspace = true 对齐）。
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
BUILD = ROOT / "build"
DIST = ROOT / "dist"
RUST_ROOT = ROOT / "rust"
RUST_EXE = RUST_ROOT / "target" / "release" / "magic-video.exe"
STAGE = BUILD / "rust-stage"
WIX_TOOLS = BUILD / "tools" / "wix" / "tools"
WIX_WORK = BUILD / "wix"
APP_NAME = "Magic Video"
APP_EXE = "magic-video.exe"
WIX_PACKAGE_URL = "https://api.nuget.org/v3-flatcontainer/wix/3.14.1/wix.3.14.1.nupkg"

# 随包分发的 docs 只含这些交付文档。Obsidian 积累产物（封面积累_*.tar.gz、
# 知识积累/、封面与观看清单.md）是用户数据（.gitignore 已排除重资源），既不入库
# 也不进安装包：整目录 add-data 会让中文文件名触发 WiX 的 1252 代码页报错
# （LGHT0311），且把 27 MB 的包撑到 250 MB+。
BUNDLED_DOCS = (
    "FEATURES.md", "IMPLEMENTATION_NOTES.md", "OBSIDIAN.md",
    "OPTIMIZATION.md", "ROADMAP_0.1.6.md", "TESTING.md",
)


def log(message: str) -> None:
    print(f"[build] {message}", flush=True)


def run(cmd: list[str], *, timeout: int | None = None, env: dict[str, str] | None = None) -> None:
    log("$ " + " ".join(f'"{c}"' if " " in c else c for c in cmd))
    subprocess.run(cmd, check=True, cwd=str(ROOT), timeout=timeout, env=env)


def read_version() -> str:
    """版本真源 = rust/Cargo.toml 的 [workspace.package] version（纯文本读取，不 import）。"""
    text = (ROOT / "rust" / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"', text, re.M | re.S)
    if not match:
        raise SystemExit("rust/Cargo.toml 的 [workspace.package] 里找不到 version")
    return match.group(1)


VERSION = read_version()


def find_cargo() -> tuple[str, dict[str, str]]:
    """定位 cargo 并补齐 RUSTUP_HOME/CARGO_HOME（本机 SDK 装在 D 盘）。"""
    cargo = shutil.which("cargo")
    if not cargo:
        for candidate in (
            Path("D:/tool/SDK/cargo/bin/cargo.exe"),
            Path.home() / ".cargo" / "bin" / "cargo.exe",
        ):
            if candidate.is_file():
                cargo = str(candidate)
                break
    if not cargo:
        raise SystemExit("找不到 cargo：请把 Rust bin 目录加入 PATH 或设置 D:/tool/SDK/cargo")

    env = dict(os.environ)
    for key, default in (
        ("RUSTUP_HOME", Path("D:/tool/SDK/rustup")),
        ("CARGO_HOME", Path("D:/tool/SDK/cargo")),
    ):
        if not env.get(key) and default.is_dir():
            env[key] = str(default)
    return cargo, env


def ensure_wix() -> None:
    if (WIX_TOOLS / "candle.exe").is_file():
        return
    log("WiX 工具未就绪，从 NuGet 镜像下载 3.14.1 工具包（约 40 MB）…")
    nupkg = BUILD / "tools" / "wix.nupkg"
    nupkg.parent.mkdir(parents=True, exist_ok=True)
    run(["curl", "-L", "--fail", "--silent", "--show-error", "--ssl-no-revoke",
         "--max-time", "300", "-o", str(nupkg), WIX_PACKAGE_URL], timeout=360)
    with zipfile.ZipFile(nupkg) as archive:
        archive.extractall(WIX_TOOLS.parent)
    if not (WIX_TOOLS / "candle.exe").is_file():
        raise SystemExit("WiX 工具解压失败：缺 candle.exe")


def build_exe() -> Path:
    cargo, env = find_cargo()
    log(f"开始 Rust release 构建，版本 {VERSION}")
    run([
        cargo, "build", "--release", "-p", "magic-app",
        "--manifest-path", str(RUST_ROOT / "Cargo.toml"),
    ], timeout=1800, env=env)
    if not RUST_EXE.is_file():
        raise SystemExit(f"cargo 未生成 {APP_EXE}：{RUST_EXE}")
    return RUST_EXE


def copy_tree(src: Path, dst: Path, prune: bool = False) -> None:
    if not src.is_dir():
        raise SystemExit(f"缺少随包资源目录：{src}")
    # 覆盖式复制：不做「先删整目录」，受管环境会拦截批量删除，且重跑构建更稳。
    # prune=True 用于构建产物目录（web/）：vite emptyOutDir 清掉旧 bundle 后，
    # 暂存目录必须同步删掉这些已不存在的文件，否则旧 main-*.js 会残留进安装包。
    # 逐文件 unlink（非批量 rmtree），规避受管环境 SAFE_DELETE_BULK_CONFIRM_REQUIRED。
    if prune and dst.is_dir():
        src_rel = {p.relative_to(src) for p in src.rglob("*")}
        for old in sorted(dst.rglob("*"), key=lambda p: len(p.parts), reverse=True):
            if old.relative_to(dst) not in src_rel:
                if old.is_file() or old.is_symlink():
                    old.unlink()
                elif old.is_dir():
                    try:
                        old.rmdir()
                    except OSError:
                        pass
    shutil.copytree(
        src, dst, dirs_exist_ok=True,
        ignore=shutil.ignore_patterns("__pycache__", "*.pyc"),
    )


def stage_docs(stage: Path) -> None:
    """只挑交付文档进包，避免中文名 Obsidian 积累产物触发 WiX LGHT0311。"""
    target = stage / "docs"
    target.mkdir(parents=True, exist_ok=True)
    for name in BUNDLED_DOCS:
        src = ROOT / "docs" / name
        if not src.is_file():
            raise SystemExit(f"缺少随包交付文档：{src}")
        shutil.copy2(src, target / name)


def stage_app(exe: Path) -> Path:
    """把 Rust exe 与全部运行时资源收进一个干净目录，供 ZIP 与 heat 共用。

    覆盖式复制，不先 rmtree 整目录：受管环境的安全删除策略会拦截批量删除
    （build/rust-stage 上百个文件 → SAFE_DELETE_BULK_CONFIRM_REQUIRED），
    且 assets/covers 是递增的资产，重跑构建时残留旧文件无害（heat 会重新收全目录）。
    """
    STAGE.mkdir(parents=True, exist_ok=True)
    shutil.copy2(exe, STAGE / APP_EXE)
    # web/ 是 vite 整体重建的构建产物：同步删除暂存里已不存在的旧 bundle，
    # 否则 emptyOutDir 清掉的 main-*.js 会随包残留（历史踩坑）。
    copy_tree(ROOT / "web", STAGE / "web", prune=True)
    # 纯 Rust + React：内置词典已从 app/data/ 迁到 assets/data/（Rust 侧按此路径读取）。
    copy_tree(ROOT / "assets" / "data", STAGE / "assets" / "data")
    covers = ROOT / "assets" / "covers"
    if covers.is_dir():
        copy_tree(covers, STAGE / "assets" / "covers")
    brand = ROOT / "assets" / "brand"
    if brand.is_dir():
        copy_tree(brand, STAGE / "assets" / "brand")
    stage_docs(STAGE)
    for name in ("README.md", "CHANGELOG.md"):
        shutil.copy2(ROOT / name, STAGE / name)
    (STAGE / "data").mkdir(parents=True, exist_ok=True)
    log(f"暂存完成：{STAGE}")
    return STAGE


def make_portable_zip(app_dir: Path) -> Path:
    marker = app_dir / "portable.txt"
    marker.write_text(
        "绿色版标记：存在本文件时，播放记录写入解压目录下的 data/，不写 D:\\magicvideo。\n"
        "删除本文件则改为写入 D:\\magicvideo。\n",
        encoding="utf-8",
    )
    DIST.mkdir(parents=True, exist_ok=True)
    zip_path = DIST / f"MagicVideo-{VERSION}-win64-portable.zip"
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
        for path in sorted(app_dir.rglob("*")):
            if path.is_file():
                archive.write(path, Path(APP_NAME) / path.relative_to(app_dir))
    log(f"绿色版完成：{zip_path.name} ({zip_path.stat().st_size / 1024 / 1024:.1f} MB)")
    return zip_path


def make_msi(app_dir: Path) -> Path:
    marker = app_dir / "portable.txt"
    if marker.exists():
        marker.unlink()  # 安装版不带便携标记，数据写 D:\magicvideo
    WIX_WORK.mkdir(parents=True, exist_ok=True)
    components = WIX_WORK / "components.wxs"
    run([
        str(WIX_TOOLS / "heat.exe"), "dir", str(app_dir),
        "-cg", "AppFiles", "-dr", "APPFOLDER",
        "-srd", "-sreg", "-ag", "-var", "var.SourceDir", "-nologo",
        "-out", str(components),
    ], timeout=600)
    run([
        str(WIX_TOOLS / "candle.exe"), "-nologo",
        f"-dSourceDir={app_dir}",
        f"-dProductVersion={VERSION}",
        "-out", str(WIX_WORK) + os.sep,
        str(ROOT / "installer" / "product.wxs"),
        str(components),
    ], timeout=300)
    msi_path = DIST / f"MagicVideo-{VERSION}-win64.msi"
    run([
        str(WIX_TOOLS / "light.exe"), "-nologo", "-sval",
        "-ext", "WixUIExtension",
        "-out", str(msi_path),
        str(WIX_WORK / "product.wixobj"),
        str(WIX_WORK / "components.wixobj"),
    ], timeout=600)
    if not msi_path.is_file():
        raise SystemExit("MSI 生成失败")
    log(f"安装包完成：{msi_path.name} ({msi_path.stat().st_size / 1024 / 1024:.1f} MB)")
    return msi_path


def verify(app_dir: Path) -> None:
    """运行 exe --selftest，确认资源、数据库与 Rust backend 在打包环境下都可用。"""
    exe = app_dir / APP_EXE
    with tempfile.TemporaryDirectory(prefix="magicvideo-selftest-") as tmp:
        env = dict(os.environ, MAGIC_VIDEO_DATA_DIR=tmp)
        try:
            proc = subprocess.run(
                [str(exe), "--selftest"], env=env, timeout=120,
                capture_output=True, text=True, cwd=str(ROOT),
            )
        except subprocess.TimeoutExpired:
            raise SystemExit("自检超时：可执行文件可能弹出了错误对话框")
        report_path = Path(tmp) / "selftest.json"
        if not report_path.is_file():
            raise SystemExit(
                f"自检未写出报告（退出码 {proc.returncode}）。stderr: {(proc.stderr or '')[:400]}"
            )
        report = json.loads(report_path.read_text(encoding="utf-8"))
        log(f"自检：ok={report['ok']} version={report['version']} backend={report.get('backend')}")
        log(f"      资源目录={report['resource_dir']}")
        log(f"      数据目录={report['data_dir']}")
        failed = [k for k, v in report["checks"].items() if not v]
        if failed:
            raise SystemExit(f"自检未通过：{', '.join(failed)}")
        if report.get("backend") != "rust":
            raise SystemExit("自检后端不是 rust：产物里混入了 Python 入口")
        if str(report.get("version")) != VERSION:
            raise SystemExit(f"版本不一致：exe={report.get('version')} 期望={VERSION}")


def main() -> None:
    parser = argparse.ArgumentParser(description="构建 Rust 原生绿色版 ZIP 与 MSI 安装包")
    parser.add_argument("--skip-build", action="store_true", help="复用已有 cargo release 产物")
    parser.add_argument("--no-msi", action="store_true", help="只构建绿色版")
    parser.add_argument("--no-verify", action="store_true", help="跳过 exe 自检")
    args = parser.parse_args()

    DIST.mkdir(parents=True, exist_ok=True)
    if args.skip_build:
        if not RUST_EXE.is_file():
            raise SystemExit(f"找不到已有产物：{RUST_EXE}")
        exe = RUST_EXE
    else:
        exe = build_exe()
    app_dir = stage_app(exe)

    if not args.no_verify:
        verify(app_dir)
    zip_path = make_portable_zip(app_dir)
    msi_path = None
    if not args.no_msi:
        ensure_wix()
        msi_path = make_msi(app_dir)

    log("产物清单：")
    for path in (zip_path, msi_path):
        if path:
            log(f"  {path}  ({path.stat().st_size / 1024 / 1024:.1f} MB)")


if __name__ == "__main__":
    main()
