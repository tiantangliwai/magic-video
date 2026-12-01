"""parity 脚本硬闸：启动即校验数据目录必须隔离，禁止连接用户真实库。

背景（2026-12-01 事故）：``tests/db_guard.py`` 把「import app.config 时刻的
``config.DB_PATH``」当作真实库保护。parity 脚本在 import 前设置
``MAGIC_VIDEO_DATA_DIR`` 后，守卫固定的反而是隔离库，真正的
``D:/magicvideo/library.db`` 完全不设防；写方法 parity 的种子 SQL 里
``DELETE FROM watched_list`` 因此清掉了用户的看过的列表。

本模块是**独立事实源**，不依赖 import 时刻的 config：
1. 数据目录必须落在 ``<项目>/data/_*`` 或系统临时目录含 ``parity`` 的子目录；
2. 设置 ``MAGIC_VIDEO_DATA_DIR``（必须在 import app.* 之前调用）；
3. patch ``sqlite3.connect``：任何名为 ``library.db`` 且不在隔离目录内的连接直接拒绝。

用法（务必在 import app.* 之前）::

    from _guard import guard
    DATA = guard(os.path.join(ROOT, "data", "_xxx_parity"))
"""
from __future__ import annotations

import os
import sqlite3
import tempfile
from pathlib import Path
from urllib.parse import unquote, urlparse

ROOT = Path(__file__).resolve().parents[2]
PROJECT_DATA = (ROOT / "data").resolve()
TMP_ROOT = Path(tempfile.gettempdir()).resolve()

_ORIGINAL_CONNECT = sqlite3.connect
_ALLOWED_DIR: Path | None = None
_INSTALLED = False


def _resolve_target(database) -> Path | None:
    if isinstance(database, bytes):
        try:
            database = database.decode("utf-8")
        except UnicodeDecodeError:
            return None
    if not isinstance(database, str) or not database.strip():
        return None
    text = database.strip()
    if text.startswith("file:"):
        text = unquote(urlparse(text).path)
        if len(text) >= 3 and text[0] == "/" and text[2] == ":":
            text = text[1:]
    if not text or text == ":memory:":
        return None
    try:
        return Path(text).expanduser().resolve()
    except OSError:
        return None


def _guarded_connect(database, *args, **kwargs):
    target = _resolve_target(database)
    if target is not None and target.name.lower() == "library.db" and _ALLOWED_DIR is not None:
        try:
            target.relative_to(_ALLOWED_DIR)
        except ValueError:
            raise AssertionError(
                f"[parity-guard] 拒绝连接非隔离数据库：{target}\n"
                f"本进程只允许访问 {_ALLOWED_DIR} 下的 library.db。\n"
                "原因：历史 parity 种子 SQL 含 DELETE FROM watched_list，"
                "写进真实库会清掉用户数据。"
            )
    return _ORIGINAL_CONNECT(database, *args, **kwargs)


def guard(data_dir) -> Path:
    """校验并设置隔离数据目录；返回归一化后的绝对路径。"""
    global _ALLOWED_DIR, _INSTALLED
    d = Path(data_dir).expanduser().resolve()
    in_project = False
    if d.is_relative_to(PROJECT_DATA):
        parts = d.relative_to(PROJECT_DATA).parts
        in_project = bool(parts) and parts[0].startswith("_")
    in_temp = False
    if d.is_relative_to(TMP_ROOT):
        in_temp = any("parity" in p.lower() for p in d.relative_to(TMP_ROOT).parts)
    if not (in_project or in_temp):
        raise SystemExit(
            f"[parity-guard] 拒绝在非隔离目录运行：{d}\n"
            f"允许的目录：<项目>/data/_* 或 {TMP_ROOT} 下含 parity 的子目录。"
        )
    os.environ["MAGIC_VIDEO_DATA_DIR"] = str(d)
    d.mkdir(parents=True, exist_ok=True)
    if not _INSTALLED:
        _ALLOWED_DIR = d
        sqlite3.connect = _guarded_connect  # type: ignore[assignment]
        _INSTALLED = True
    return d
