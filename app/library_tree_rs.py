"""Rust 迁移阶段 3：library_tree 的可回滚代理。

默认（未设 MAGIC_RS_TREE）业务侧仍会拿到纯 Python 的 app.library_tree；
设置 MAGIC_RS_TREE=1 时由 app/__init__.py 把 app.library_tree 指向本代理：
- 有 app/magic_tree.pyd → build_tree 走 Rust，其余函数/常量继续转发给 Python 原模块；
- .pyd 缺失或加载失败 → 自动降级为 Python build_tree，业务零感知。

原 app/library_tree.py 保持不动，继续作为 parity golden 与回滚路径。
"""
from __future__ import annotations

import importlib
import os

_py = importlib.import_module(__package__ + ".library_tree")

_BACKEND = "python"
_rs_build_tree = None

if os.environ.get("MAGIC_RS_TREE") == "1":
    try:
        from . import magic_tree as _rust

        if hasattr(_rust, "build_tree"):
            _rs_build_tree = _rust.build_tree
            _BACKEND = "rust"
    except (ImportError, OSError):
        _rs_build_tree = None
        _BACKEND = "python"

# 先整包转发 Python 原模块（含 _file_order / series_tree 等内部函数），再覆盖 build_tree。
for _name in dir(_py):
    if _name.startswith("__"):
        continue
    globals()[_name] = getattr(_py, _name)

if _rs_build_tree is not None:
    build_tree = _rs_build_tree

BACKEND = _BACKEND
RUST_BUILD_TREE = _rs_build_tree
