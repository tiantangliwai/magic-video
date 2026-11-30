"""Magic Video - 本地视频播放历史与续播工具。"""
import os as _os
import sys as _sys

__version__ = "0.1.9"

# Rust 迁移阶段 1 的零侵入切换点：
# 调用方一律写 ``from app import textmatch``，这里在包初始化时决定它拿到哪个实现。
# - 未设环境变量 → 原来的纯 Python app/textmatch.py（默认，100% 向后兼容）
# - MAGIC_RS_TEXTMATCH=1 → app/textmatch_rs.py 代理（内部选 Rust .pyd，失败自动降级）
# 删除环境变量即秒级回滚；textmatch.py 原文件不动，继续作 parity golden。
if _os.environ.get("MAGIC_RS_TEXTMATCH") == "1":
    from . import textmatch_rs as textmatch
else:
    from . import textmatch

# Rust 迁移阶段 3 的切换点：library_tree.build_tree 是纯函数，调用方统一写
# ``from app import library_tree`` / ``from . import library_tree``，这里决定包属性指向。
# - 未设环境变量 → 原来的纯 Python app/library_tree.py（默认，100% 向后兼容）
# - MAGIC_RS_TREE=1 → app/library_tree_rs.py 代理（内部选 Rust .pyd，失败自动降级）
if _os.environ.get("MAGIC_RS_TREE") == "1":
    from . import library_tree_rs as library_tree
else:
    from . import library_tree

# Rust 迁移阶段 4 的切换点：只替换 db.py 的单语句底座原语；
# get_conn/session 仍由 Python 提供（返回 sqlite3.Connection，跨语言不可透传）。
# - 未设环境变量 → 原来的纯 Python app/db.py（默认，100% 向后兼容）
# - MAGIC_RS_DB=1 → app/db_rs.py 代理（内部选 Rust .pyd，失败自动降级）
if _os.environ.get("MAGIC_RS_DB") == "1":
    from . import db_rs as db
else:
    from . import db

# Rust 迁移阶段 6 的切换点：blacklist 是展示层过滤纯函数，调用方统一写
# ``from app import blacklist`` / ``from . import blacklist``，这里决定包属性指向。
# - 未设环境变量 → 原来的纯 Python app/blacklist.py（默认，100% 向后兼容）
# - MAGIC_RS_BLACKLIST=1 → app/blacklist_rs.py 代理（内部选 Rust .pyd，失败自动降级）
if _os.environ.get("MAGIC_RS_BLACKLIST") == "1":
    from . import blacklist_rs as blacklist
else:
    from . import blacklist
