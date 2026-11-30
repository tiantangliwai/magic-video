"""Rust 迁移阶段 6：listimport.py 的可回滚代理。

默认（未设 MAGIC_RS_IO）调用方仍拿到纯 Python 的 app.listimport；
设置 MAGIC_RS_IO=1 且 magic_io.pyd 存在时：
- 纯解析函数（detect_format / _to_int / parse_mal_xml / _load_json_items /
  parse_bangumi_json / safe_folder 相关）走 Rust；
- parse_any 的 text 分支必须委托 Python——importer.parse_text 含在线词典匹配，
  无法在纯逻辑层复刻；Rust 侧返回 delegate 标记，代理据此转回 Python；
- read_file（文件 IO）/ _record（依赖 importer._make_record）保留 Python。

.pyd 缺失或加载失败 → 全部静默降级到 Python 原模块。
"""
from __future__ import annotations

import importlib
import os

_py = importlib.import_module(__package__ + ".listimport")

_BACKEND = "python"
_rust = None

if os.environ.get("MAGIC_RS_IO") == "1":
    try:
        from . import magic_io as _candidate

        if hasattr(_candidate, "parse_mal_xml") and hasattr(_candidate, "parse_any"):
            _rust = _candidate
            _BACKEND = "rust"
    except (ImportError, OSError):
        _rust = None
        _BACKEND = "python"

# 先转发 Python 原模块全部名字（含 importer / MAL_STATUS / read_file / 常量）。
for _name in dir(_py):
    if _name.startswith("__"):
        continue
    globals()[_name] = getattr(_py, _name)


def detect_format(filename: str = "", text: str = "") -> str:
    if _rust is None:
        return _py.detect_format(filename, text)
    return _rust.detect_format(filename, text)


def _to_int(value) -> int:
    if _rust is None:
        return _py._to_int(value)
    try:
        return _rust.to_int(value)
    except (TypeError, ValueError):
        return _py._to_int(value)


def parse_mal_xml(text: str) -> dict:
    if _rust is None:
        return _py.parse_mal_xml(text)
    return dict(_rust.parse_mal_xml(text))


def _load_json_items(text: str):
    if _rust is None:
        return _py._load_json_items(text)
    return _rust.load_json_items(text)


def parse_bangumi_json(text: str) -> dict:
    if _rust is None:
        return _py.parse_bangumi_json(text)
    return dict(_rust.parse_bangumi_json(text))


def parse_any(filename: str = "", text: str = "") -> dict:
    if _rust is None:
        return _py.parse_any(filename, text)
    result = dict(_rust.parse_any(filename, text))
    if result.pop("delegate_to_python", False):
        # text 分支：在线匹配在 Python 侧产生，Rust 只负责 format 判定。
        py_result = dict(_py.parse_any(filename, text))
        py_result["format"] = result.get("format", "text")
        return py_result
    return result
