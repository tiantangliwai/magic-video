"""Rust 迁移阶段 6：blacklist.py 的可回滚代理。

默认（未设 MAGIC_RS_BLACKLIST）调用方仍拿到纯 Python 的 app.blacklist；
设置 MAGIC_RS_BLACKLIST=1 时，app/__init__.py 把 app.blacklist 指向本代理：
- 有 app/magic_blacklist.pyd → 归一化 / 命中判定 / 过滤 / SQL 谓词走 Rust；
- .pyd 缺失或加载失败 → 静默降级到 Python 原模块。

状态读取（settings + write_count）仍走 Python db：Rust 侧是注入式纯函数，
词表 / 开关由本代理按 (DB_PATH, write_count) 缓存快照后传入，语义与 Python `_state()` 一致。
"""
from __future__ import annotations

import importlib
import os

from . import config

_py = importlib.import_module(__package__ + ".blacklist")

_BACKEND = "python"
_rust = None

if os.environ.get("MAGIC_RS_BLACKLIST") == "1":
    try:
        from . import magic_blacklist as _candidate

        if hasattr(_candidate, "build_state") and hasattr(_candidate, "match_text"):
            _rust = _candidate
            _BACKEND = "rust"
    except (ImportError, OSError):
        _rust = None
        _BACKEND = "python"

# 先转发 Python 原模块全部名字（含 _STATE / _ROW_KEYS / _VARIANTS 等私有名）。
for _name in dir(_py):
    if _name.startswith("__"):
        continue
    globals()[_name] = getattr(_py, _name)

_rs_state_cache: dict = {"version": None, "state": None}


def _rust_state():
    """按 (DB_PATH, write_count) 构建 Rust state 快照，对齐 Python `_state()` 失效条件。"""
    version = (str(config.DB_PATH), _py.db.write_count())
    if _rs_state_cache["version"] != version:
        raw_words = str(_py.db.get_setting("video_blacklist") or "")
        raw_paths = str(_py.db.get_setting("video_blacklist_paths") or "")
        flag = str(_py.db.get_setting("blacklist_enabled") or "")
        _rs_state_cache["state"] = _rust.build_state(raw_words, raw_paths, flag)
        _rs_state_cache["version"] = version
    return _rs_state_cache["state"]


def invalidate() -> None:
    _py.invalidate()
    _rs_state_cache["version"] = None


def normalize_name(text) -> str:
    if _rust is None:
        return _py.normalize_name(text)
    return _rust.normalize_name(str(text or ""))


def normalize_path(text) -> str:
    if _rust is None:
        return _py.normalize_path(text)
    return _rust.normalize_path(str(text or ""))


def keywords() -> list[str]:
    if _rust is None:
        return _py.keywords()
    return list(_rust_state()["keywords"])


def norm_keywords() -> list[str]:
    if _rust is None:
        return _py.norm_keywords()
    return list(_rust_state()["norm"])


def path_keywords() -> list[str]:
    if _rust is None:
        return _py.path_keywords()
    return list(_rust_state()["paths"])


def enabled() -> bool:
    if _rust is None:
        return _py.enabled()
    return bool(_rust_state()["enabled"])


def active() -> bool:
    if _rust is None:
        return _py.active()
    return bool(_rust.active(_rust_state()))


def hit(*names) -> bool:
    if _rust is None:
        return _py.hit(*names)
    return bool(_rust.hit([str(n or "") for n in names], _rust_state()))


def path_hit(path) -> bool:
    if _rust is None:
        return _py.path_hit(path)
    return bool(_rust.path_hit(str(path or ""), _rust_state()))


def filter_rows(rows, keys=_py._ROW_KEYS) -> list[dict]:
    if _rust is None:
        return _py.filter_rows(rows, keys)
    return _rust.filter_rows(list(rows or []), list(keys), _rust_state())


def sql_clause(alias: str = "f"):
    if _rust is None:
        return _py.sql_clause(alias)
    return _rust.sql_clause(alias, _rust_state())


def status() -> dict:
    if _rust is None:
        return _py.status()
    return dict(_rust.status(_rust_state()))


BACKEND = _BACKEND
RUST_MODULE = _rust
