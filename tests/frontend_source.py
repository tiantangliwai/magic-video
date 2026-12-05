"""React 前端静态契约的单一读数入口。

v0.1.13 之后前端从 ``web/app.js``（原生 JS 单引擎）整体重写为
``web-react/src/**/*.tsx``（Vite + React + TypeScript），``web/`` 只是构建产物。
所有"读前端源码断言接口 / 按钮 / 状态机"的用例统一从这里取文本，
避免测试直接依赖已被删除的历史文件或带内容哈希的构建产物。
"""
from __future__ import annotations

from functools import lru_cache
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REACT_SRC = ROOT / "web-react" / "src"


@lru_cache(maxsize=1)
def frontend_js() -> str:
    """返回全部 React 源码（按相对路径排序），供旧式静态契约断言使用。"""
    files = sorted(
        [*REACT_SRC.rglob("*.ts"), *REACT_SRC.rglob("*.tsx")],
        key=lambda p: p.relative_to(REACT_SRC).as_posix(),
    )
    if not files:
        raise AssertionError(f"找不到 React 源码：{REACT_SRC}")
    return "\n".join(p.read_text(encoding="utf-8") for p in files)


def index_html() -> str:
    """桌面主页面源码（不是构建产物）。"""
    return (ROOT / "web-react" / "index.html").read_text(encoding="utf-8")


def player_html() -> str:
    """PWA 播放页源码（不是构建产物）。"""
    return (ROOT / "web-react" / "player.html").read_text(encoding="utf-8")


def player_source() -> str:
    """PWA 播放页 HTML（CSS / meta）+ React 播放器组件源码。"""
    return player_html() + "\n" + (REACT_SRC / "player.tsx").read_text(encoding="utf-8")
