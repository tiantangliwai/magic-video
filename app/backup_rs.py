"""Rust 迁移阶段 6：backup.py 的可回滚代理。

默认（未设 MAGIC_RS_IO）调用方仍拿到纯 Python 的 app.backup；
设置 MAGIC_RS_IO=1 且 magic_io.pyd 存在时，两个纯函数走 Rust：
- _normalize_rows（备份行规整，只保留真实列）
- _safe_folder（作品名 → 合法目录名，含 strip(" .") 与 80 字符截断）
其余（备份/恢复事务、DB 读写、文件 IO）全部保留 Python。

.pyd 缺失或加载失败 → 全部静默降级到 Python 原模块。
"""
from __future__ import annotations

import importlib
import os

_py = importlib.import_module(__package__ + ".backup")

_BACKEND = "python"
_rust = None

if os.environ.get("MAGIC_RS_IO") == "1":
    try:
        from . import magic_io as _candidate

        if hasattr(_candidate, "normalize_rows") and hasattr(_candidate, "safe_folder"):
            _rust = _candidate
            _BACKEND = "rust"
    except (ImportError, OSError):
        _rust = None
        _BACKEND = "python"

# 先转发 Python 原模块全部名字（含常量 / 事务函数 / DB 操作）。
for _name in dir(_py):
    if _name.startswith("__"):
        continue
    globals()[_name] = getattr(_py, _name)


def _normalize_rows(raw, columns: list[str]):
    if _rust is None:
        return _py._normalize_rows(raw, columns)
    result = _rust.normalize_rows(raw, columns)
    return list(result["used"]), [tuple(row) for row in result["values"]]


def _safe_folder(title: str) -> str:
    if _rust is None:
        return _py._safe_folder(title)
    return _rust.safe_folder(title)
