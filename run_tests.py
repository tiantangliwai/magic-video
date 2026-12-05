"""Magic Video 静态契约测试入口（纯 Rust + React 架构）。

    python run_tests.py            # 跑全部测试
    python -m unittest discover -s tests -v

保留的测试都是读源码文本的静态契约（Rust / React / 打包产物），不连接数据库、
不实例化 Api，因此无需数据库隔离守卫。每次运行把结果快照写到
data/test_last.json，供自测报告读取。
"""
from __future__ import annotations

import json
import os
import re
import sys
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))


def _read_version() -> str:
    """版本真源 = rust/Cargo.toml 的 [workspace.package] version。"""
    text = (ROOT / "rust" / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"', text, re.M | re.S)
    assert m, "rust/Cargo.toml 找不到 workspace version"
    return m.group(1)


__version__ = _read_version()


def _count_modules(suite) -> dict:
    counts: dict[str, int] = {}
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            for key, value in _count_modules(item).items():
                counts[key] = counts.get(key, 0) + value
        else:
            module = item.__class__.__module__
            counts[module] = counts.get(module, 0) + 1
    return counts


def _write_result(result, duration: float, modules: dict, data_dir: Path) -> None:
    """写结果快照；失败也不影响测试退出码（例如只读目录）。"""
    payload = {
        "timestamp": time.strftime("%Y-%m-%d %H:%M:%S"),
        "version": __version__,
        "python": sys.version.split()[0],
        "total": result.testsRun,
        "passed": result.testsRun - len(result.failures) - len(result.errors) - len(result.skipped),
        "failures": len(result.failures),
        "errors": len(result.errors),
        "skipped": len(result.skipped),
        "success": result.wasSuccessful(),
        "duration_sec": round(duration, 2),
        "modules": modules,
    }
    try:
        data_dir.mkdir(parents=True, exist_ok=True)
        (data_dir / "test_last.json").write_text(
            json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8"
        )
    except OSError as exc:
        print(f"（提示：测试结果快照写入失败：{exc}）")


def main() -> int:
    data_dir = Path(os.environ.get("MAGIC_VIDEO_DATA_DIR", r"D:\magicvideo")).resolve()
    suite = unittest.defaultTestLoader.discover(str(ROOT / "tests"), top_level_dir=str(ROOT))
    # TestSuite.run() 之后会清空内部用例列表，模块统计必须在运行前取
    modules = _count_modules(suite)
    started = time.perf_counter()
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    elapsed = time.perf_counter() - started
    _write_result(result, elapsed, modules, data_dir)
    print(f"\n共 {result.testsRun} 个用例 | 失败 {len(result.failures)} | 错误 {len(result.errors)} "
          f"| 跳过 {len(result.skipped)}")
    print(f"结果快照：{data_dir / 'test_last.json'}")
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
