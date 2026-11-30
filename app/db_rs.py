"""Rust 迁移阶段 4：db.py 底座的可回滚代理。

默认（未设 MAGIC_RS_DB）业务侧仍拿到纯 Python 的 app.db；
设置 MAGIC_RS_DB=1 时，app/__init__.py 把 app.db 指向本代理：
- 有 app/magic_db.pyd → 连接 / 建表迁移 / 通用 SQL 原语 / 设置读写走 Rust；
- .pyd 缺失或加载失败 → 静默降级到 Python 原模块。

get_conn / session 仍转发 Python：它们返回 sqlite3.Connection，跨语言对象无法透传；
需要事务的调用方保持原行为，本代理只替换单语句原语与设置读写。
"""
from __future__ import annotations

import importlib
import os

from . import config

_py = importlib.import_module(__package__ + ".db")

_BACKEND = "python"
_rust = None

if os.environ.get("MAGIC_RS_DB") == "1":
    try:
        from . import magic_db as _candidate

        if hasattr(_candidate, "init_db"):
            _rust = _candidate
            _BACKEND = "rust"
    except (ImportError, OSError):
        _rust = None
        _BACKEND = "python"

# 先转发 Python 原模块全部名字（含 get_conn / session / 私有状态），再覆盖已迁移原语。
for _name in dir(_py):
    if _name.startswith("__"):
        continue
    globals()[_name] = getattr(_py, _name)


def _path() -> str:
    return str(config.DB_PATH)


def _defaults_values() -> dict:
    # all_settings 要保留 config.DEFAULTS 的原始 int/str 类型，不能统一 str()。
    return {str(k): v for k, v in config.DEFAULTS.items()}


def init_db() -> None:
    if _rust is None:
        return _py.init_db()
    _rust.init_db(_path(), _defaults_values())


def rows(sql: str, params=()) -> list[dict]:
    if _rust is None:
        return _py.rows(sql, params)
    return _rust.rows(_path(), sql, list(params))


def row(sql: str, params=()):
    if _rust is None:
        return _py.row(sql, params)
    return _rust.row(_path(), sql, list(params))


def scalar(sql: str, params=()):
    if _rust is None:
        return _py.scalar(sql, params)
    return _rust.scalar(_path(), sql, list(params))


def execute(sql: str, params=()) -> int:
    if _rust is None:
        return _py.execute(sql, params)
    return int(_rust.execute(_path(), sql, list(params)))


def executemany(sql: str, seq) -> int:
    if _rust is None:
        return _py.executemany(sql, seq)
    return int(_rust.executemany(_path(), sql, [list(x) for x in seq]))


def write_count() -> int:
    return int(_rust.write_count()) if _rust is not None else _py.write_count()


def get_setting(key: str, default=None):
    if _rust is None:
        return _py.get_setting(key, default)
    return _rust.get_setting(_path(), key, default, _defaults_values())


def get_int(key: str, default: int = 0) -> int:
    if _rust is None:
        return _py.get_int(key, default)
    return int(_rust.get_int(_path(), key, default, _defaults_values()))


def set_setting(key: str, value) -> None:
    if _rust is None:
        return _py.set_setting(key, value)
    _rust.set_setting(_path(), key, str(value))


def all_settings() -> dict:
    if _rust is None:
        return _py.all_settings()
    return _rust.all_settings(_path(), _defaults_values())


def is_busy(exc: BaseException) -> bool:
    if _rust is None:
        return _py.is_busy(exc)
    return bool(_rust.is_busy(str(exc)))


def now() -> str:
    return _rust.now() if _rust is not None else _py.now()


def checkpoint(mode: str = "TRUNCATE") -> None:
    if _rust is None:
        return _py.checkpoint(mode)
    _rust.checkpoint(_path(), mode)


BACKEND = _BACKEND
RUST_MODULE = _rust
