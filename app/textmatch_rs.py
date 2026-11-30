"""textmatch 的可回滚后端代理。

生产代码仍然写 ``from app import textmatch``；真正的切换发生在
``app/__init__.py``：当环境变量 ``MAGIC_RS_TEXTMATCH=1`` 时，把 ``app.textmatch``
指向本模块，否则保持原来的纯 Python ``app/textmatch.py``。

本模块自身再决定用哪个实现：

* 环境变量 ``MAGIC_RS_TEXTMATCH=1`` 且 ``app/magic_text.pyd`` 存在 → Rust 实现；
* 其余情况（含 .pyd 缺失/加载失败）→ 静默回退纯 Python 实现。

设计约束：
* ``app/textmatch.py`` 原文件**不改**，继续作为跨语言 parity 的 golden 基准；
* API 与 ``textmatch.py`` 完全一致（8 个函数 + 2 个常量），调用方零改动；
* 回滚 = 删除环境变量，无需改代码、无需重编译、无需重启除进程外任何东西。
"""
from __future__ import annotations

import os

from . import textmatch as _py

_BACKEND = "python"
_impl = _py

if os.environ.get("MAGIC_RS_TEXTMATCH") == "1":
    try:
        from . import magic_text as _rust  # app/magic_text.pyd（Rust 扩展）
        # 自检：Rust 模块必须提供全部 API，缺任意一个就整体回退
        _required = (
            "normalize", "clean_title", "looks_like_release", "query_variants",
            "loose_title_hit", "match_score", "matches", "local_hit",
            "LOOSE_MIN_CJK", "LOOSE_BIGRAM_COVER",
        )
        if all(hasattr(_rust, name) for name in _required):
            _impl = _rust
            _BACKEND = "rust"
    except (ImportError, OSError):
        # .pyd 缺失、架构不符、依赖缺失——静默降级，不影响起播
        _impl = _py

BACKEND = _BACKEND

# ---- 与 textmatch.py 一一对应的公开 API ----
normalize = _impl.normalize
clean_title = _impl.clean_title
looks_like_release = _impl.looks_like_release
query_variants = _impl.query_variants
loose_title_hit = _impl.loose_title_hit
match_score = _impl.match_score
matches = _impl.matches
local_hit = _impl.local_hit
LOOSE_MIN_CJK = _impl.LOOSE_MIN_CJK
LOOSE_BIGRAM_COVER = _impl.LOOSE_BIGRAM_COVER
