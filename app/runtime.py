"""运行形态与进程启动命令：源码版与 PyInstaller 打包版共用。

打包版只有一个可执行文件，托盘守护通过 ``--daemon`` 参数复用同一个 exe；
源码版仍用 ``pythonw.exe + daemon.py / run.py``。
"""
from __future__ import annotations

import sys
from pathlib import Path


def is_frozen() -> bool:
    """是否运行在 PyInstaller 打包出的可执行文件里。"""
    return bool(getattr(sys, "frozen", False))


def executable() -> Path:
    return Path(sys.executable).resolve()


def source_root() -> Path:
    return Path(__file__).resolve().parent.parent


def _pythonw() -> Path:
    candidate = executable().with_name("pythonw.exe")
    return candidate if candidate.exists() else executable()


def main_command() -> list[str]:
    """打开主窗口的命令。"""
    if is_frozen():
        return [str(executable())]
    return [str(_pythonw()), str(source_root() / "run.py")]


def daemon_command() -> list[str]:
    """启动托盘守护进程的命令。"""
    if is_frozen():
        return [str(executable()), "--daemon"]
    return [str(_pythonw()), str(source_root() / "daemon.py")]


def remote_command() -> list[str]:
    """启动 iPhone PWA 远程服务的命令。

    打包版只有一个 exe（PyInstaller --onedir），包里没有可执行的 python，
    所以必须像守护一样「重新执行自身 exe + 参数分支」，不能 ``python -m``；
    源码版用 pythonw.exe 直接跑 ``-m app.remote_server``（无控制台）。

    **token 刻意不进命令行**：cmdline 会被进程列表 / psutil 扫到，同机用户可见；
    服务自己从 settings 的 remote_token 读取（见 remote_server.serve_forever）。
    host/port 也不传，让服务读库里的 remote_bind/remote_port，保证界面配置即生效。
    """
    if is_frozen():
        return [str(executable()), "--remote-server"]
    return [str(_pythonw()), "-m", "app.remote_server"]


def command_line(parts: list[str]) -> str:
    """把命令数组转成注册表 Run 项可用的字符串（逐段加引号）。"""
    return " ".join(f'"{part}"' for part in parts)
