"""Rust 迁移阶段 6：watchlist.py 的可回滚代理。

默认（未设 MAGIC_RS_WATCHLIST）调用方仍拿到纯 Python 的 app.watchlist；
设置 MAGIC_RS_WATCHLIST=1 且 .pyd 存在时：
- 纯字符串（clean_line / parse_sections / preview）与简单 DB CRUD（add / import_text /
  set_downloaded / rename / remove / move / move_top）走 Rust；
- match_files / media_index 保留 Python（依赖 MediaIndex 类的懒加载倒排派生字段，
  内部已复用 textmatch 的 Rust 后端）；
- items 走 Rust：Python 侧用 Rust 的 media_haystacks 构造 media 索引注入，
  查表 + 关键词过滤 + 本地匹配 + 统计全在 Rust。

.pyd 缺失或加载失败 → 全部静默降级到 Python 原模块。
"""
from __future__ import annotations

import importlib
import os

from . import config

_py = importlib.import_module(__package__ + ".watchlist")

_BACKEND = "python"
_rust = None

if os.environ.get("MAGIC_RS_WATCHLIST") == "1":
    try:
        from . import magic_watchlist as _candidate

        if hasattr(_candidate, "parse_sections") and hasattr(_candidate, "add"):
            _rust = _candidate
            _BACKEND = "rust"
    except (ImportError, OSError):
        _rust = None
        _BACKEND = "python"

# 先转发 Python 原模块全部名字（含 MediaIndex / match_files / items / 常量）。
for _name in dir(_py):
    if _name.startswith("__"):
        continue
    globals()[_name] = getattr(_py, _name)


def _defaults():
    return {str(k): v for k, v in config.DEFAULTS.items()}


def _path() -> str:
    return str(config.DB_PATH)


def clean_line(line: str) -> str:
    if _rust is None:
        return _py.clean_line(line)
    return _rust.clean_line(line)


def parse_sections(text: str) -> list[dict]:
    if _rust is None:
        return _py.parse_sections(text)
    return [dict(x) for x in _rust.parse_sections(text)]


def preview(text: str) -> dict:
    if _rust is None:
        return _py.preview(text)
    return dict(_rust.preview(text))


def import_text(text: str, replace: bool = False) -> dict:
    if _rust is None:
        return _py.import_text(text, replace)
    return dict(_rust.import_text(_path(), text, bool(replace), _defaults()))


def add(title: str, downloaded: bool = False) -> dict:
    if _rust is None:
        return _py.add(title, downloaded)
    return dict(_rust.add(_path(), title, downloaded, _defaults()))


def set_downloaded(item_id, downloaded: bool) -> dict:
    if _rust is None:
        return _py.set_downloaded(item_id, downloaded)
    return dict(_rust.set_downloaded(_path(), item_id, downloaded))


def rename(item_id, title: str) -> dict:
    if _rust is None:
        return _py.rename(item_id, title)
    return dict(_rust.rename(_path(), item_id, title))


def remove(item_id) -> dict:
    if _rust is None:
        return _py.remove(item_id)
    return dict(_rust.remove(_path(), item_id))


def move(item_id, delta: int) -> dict:
    if _rust is None:
        return _py.move(item_id, delta)
    return dict(_rust.move(_path(), item_id, delta))


def move_top(item_id) -> dict:
    if _rust is None:
        return _py.move_top(item_id)
    return dict(_rust.move_top(_path(), item_id))


def items(keyword: str = "") -> dict:
    """追剧列表全量 + 本地匹配。Rust 侧查 watchlist + 匹配 + 统计。"""
    if _rust is None:
        return _py.items(keyword)
    # media 索引由 Rust 的 media_haystacks 构造（含黑名单 SQL 粗筛），
    # 对齐 Python 的 media_index()；blacklist state 取当前设置。
    from . import blacklist as _bl
    state = _bl._state()
    media = _rust.media_haystacks(_path(), state, _defaults())
    return dict(_rust.items(_path(), keyword, media, _defaults()))


BACKEND = _BACKEND
RUST_MODULE = _rust
