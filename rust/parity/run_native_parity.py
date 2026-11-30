"""magic-native 跨语言 parity：app 纯函数 vs Rust CLI。

全程只调纯函数，不碰真实库 / 注册表 / 音频设备 / 窗口 / 文件。
binding/speed_step 通过 monkeypatch db.get_setting 对齐外部输入。
逐条 diff，全部一致退出码 0。
"""
from __future__ import annotations

import json
import random
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import (bluetooth, config, file_ops, potplayer, runtime,  # noqa: E402
                 single_instance, theme_native)

CLI = ROOT / "rust" / "target" / "debug" / "native_parity_cli.exe"
if not CLI.exists():
    print(f"ERROR: 未找到 {CLI}，请先 cargo build -p magic-native --bin native_parity_cli")
    sys.exit(2)


def close(a, b):
    """数值近似比较（浮点 round 用）。"""
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(float(a) - float(b)) < 1e-9
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(close(x, y) for x, y in zip(a, b))
    return a == b


cases = []  # list of (case_dict, python_expected_callable)


def add(case, expected):
    cases.append((case, expected))


# ---- 常量表 ----
def const_expected():
    return {
        "MUTEX_NAME": single_instance.MUTEX_NAME,
        "DAEMON_MUTEX_NAME": single_instance.DAEMON_MUTEX_NAME,
        "WINDOW_TITLE": single_instance.WINDOW_TITLE,
        "ERROR_ALREADY_EXISTS": single_instance.ERROR_ALREADY_EXISTS,
        "SW_RESTORE": single_instance.SW_RESTORE,
        "SMTO_ABORTIFHUNG": single_instance.SMTO_ABORTIFHUNG,
        "WM_USER": potplayer.WM_USER,
        "POT_GET_TOTAL_TIME": potplayer.POT_GET_TOTAL_TIME,
        "POT_GET_CURRENT_TIME": potplayer.POT_GET_CURRENT_TIME,
        "POT_GET_PLAY_STATUS": potplayer.POT_GET_PLAY_STATUS,
        "POT_SET_CURRENT_TIME": potplayer.POT_SET_CURRENT_TIME,
        "POT_SET_PLAY_STATUS": potplayer.POT_SET_PLAY_STATUS,
        "POT_SEND_VIRTUAL_KEY": potplayer.POT_SEND_VIRTUAL_KEY,
        "VK_CODES": [[k, v] for k, v in potplayer.VK_CODES.items()],
        "DEFAULT_KEY_BINDINGS": [[k, v] for k, v in potplayer.DEFAULT_KEY_BINDINGS.items()],
        "SPEED_STEPS": list(potplayer.SPEED_STEPS),
        "DEFAULT_SPEED_STEP": potplayer.DEFAULT_SPEED_STEP,
        "DWMWA_USE_IMMERSIVE_DARK_MODE": theme_native.DWMWA_USE_IMMERSIVE_DARK_MODE,
        "DWMWA_USE_IMMERSIVE_DARK_MODE_OLD": theme_native.DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
        "DWMWA_BORDER_COLOR": theme_native.DWMWA_BORDER_COLOR,
        "DWMWA_CAPTION_COLOR": theme_native.DWMWA_CAPTION_COLOR,
        "DWMWA_TEXT_COLOR": theme_native.DWMWA_TEXT_COLOR,
        "DWMWA_COLOR_DEFAULT": theme_native.DWMWA_COLOR_DEFAULT,
        "DARK_CAPTION": theme_native._DARK_CAPTION,
        "DARK_BORDER": theme_native._DARK_BORDER,
        "DARK_TEXT": theme_native._DARK_TEXT,
        "DISABLED": bluetooth.DISABLED,
        "SWITCHED": bluetooth.SWITCHED,
        "ACTIVE": bluetooth.ACTIVE,
        "LINK_DOWN": bluetooth.LINK_DOWN,
        "NOT_FOUND": bluetooth.NOT_FOUND,
        "ERROR": bluetooth.ERROR,
        "VIDEO_EXTS": sorted(config.VIDEO_EXTS),
        "BLOCKED_PARTS": sorted(file_ops._BLOCKED_PARTS),
    }


add({"op": "constants"}, const_expected)

# ---- runtime ----
EXE = r"D:\tool\DAUM\PotPlayer\Magic Video.exe"
PYW = r"D:\tool\DAUM\PotPlayer\pythonw.exe"
ROOTP = r"D:\project\magic video"
for frozen in (True, False):
    add({"op": "main_command", "frozen": frozen, "exe": EXE, "pythonw": PYW, "root": ROOTP},
        lambda f=frozen: ([EXE] if f else [PYW, str(Path(ROOTP) / "run.py")]))
    add({"op": "daemon_command", "frozen": frozen, "exe": EXE, "pythonw": PYW, "root": ROOTP},
        lambda f=frozen: ([EXE, "--daemon"] if f else [PYW, str(Path(ROOTP) / "daemon.py")]))
    add({"op": "remote_command", "frozen": frozen, "exe": EXE, "pythonw": PYW},
        lambda f=frozen: ([EXE, "--remote-server"] if f else [PYW, "-m", "app.remote_server"]))
    add({"op": "autostart_command", "frozen": frozen, "exe": EXE, "pythonw": PYW, "root": ROOTP},
        lambda f=frozen: runtime.command_line(
            [EXE, "--daemon"] if f else [PYW, str(Path(ROOTP) / "daemon.py")]))

for parts in ([], [EXE], [PYW, str(Path(ROOTP) / "daemon.py")], ['a b', 'c"d', '']):
    add({"op": "command_line", "parts": parts}, lambda p=parts: runtime.command_line(p))

# ---- potplayer: round（Python 内建 round 即 banker's rounding） ----
ROUND_SAMPLES = [0.5, 1.5, 2.5, -0.5, -1.5, 1.25, 0.1, 0.4999999, 3.0, 0.0, -2.0,
                 2.675, 1.005, 33.333, 66.667, 99.999]
for x in ROUND_SAMPLES:
    add({"op": "py_round_int", "x": x}, lambda v=x: round(v))
    add({"op": "py_round2", "x": x}, lambda v=x: round(v, 2))

# ---- potplayer: parse_media_name ----
MEDIA_TITLES = [
    "Attack on Titan - 01.mkv - PotPlayer",
    "葬送的芙莉莲 第03话.mkv - PotPlayer 2.0",
    "no separator here.mkv",
    "  spaced title  -  PotPlayer",
    "Title - potplayer lowercase",
    "A - B - PotPlayer",
    "", "   ",
]
for title in MEDIA_TITLES:
    add({"op": "parse_media_name", "title": title}, lambda t=title: potplayer.parse_media_name(t))

# ---- potplayer: format_seek ----
for ms in [-100, 0, 999, 1000, 61000, 3600000, 3661000, 35999000, 999999999]:
    add({"op": "format_seek", "ms": ms}, lambda m=ms: potplayer.format_seek(m))

# ---- potplayer: binding / speed_step（monkeypatch db.get_setting） ----
_orig_get = potplayer.db.get_setting
for action in list(potplayer.DEFAULT_KEY_BINDINGS.keys()) + ["unknown", "play_pause"]:
    for override in (None, "", "space", "ZZZ", "LEFT", "Down", "  c  "):
        def make(action, override):
            def run():
                potplayer.db.get_setting = (lambda key, default: override if override is not None else default)
                try:
                    return potplayer.binding(action)
                finally:
                    potplayer.db.get_setting = _orig_get
            return run
        case = {"op": "binding", "action": action}
        if override is not None:
            case["override"] = override
        add(case, make(action, override))

for override in (None, "", "0.1", "0.25", "0.5", "1.0", "0.3", "abc", " 0.5 "):
    def make_step(override):
        def run():
            potplayer.db.get_setting = (lambda key, default: override if override is not None else default)
            try:
                return potplayer.speed_step()
            finally:
                potplayer.db.get_setting = _orig_get
        return run
    case = {"op": "speed_step"}
    if override is not None:
        case["override"] = override
    add(case, make_step(override))

# ---- potplayer: speed_plan（patch speed_step 给固定 step） ----
_orig_speed_step = potplayer.speed_step
for target in (0, -1, 0.5, 1.0, 1.1, 1.25, 1.5, 2.0, 2.7, 3.0, 4.0, 4.1, "abc"):
    for step in (0.1, 0.25, 0.5):
        def make_plan(target, step):
            def run():
                potplayer.speed_step = lambda: step
                try:
                    return potplayer.speed_plan(target)
                finally:
                    potplayer.speed_step = _orig_speed_step
            return run
        add({"op": "speed_plan", "target": float(target) if isinstance(target, (int, float)) else str(target),
             "step": step}, make_plan(target, step))

# ---- potplayer: healthy / state_label ----
for vol, state in [(50, 2), (0, 1), (100, -1), (101, 2), (-1, 2), (50, 0), (50, 3)]:
    # 复刻 potplayer.py:160-161 的判定式（self_check 本身只收 hwnd，靠 send 取数）。
    add({"op": "healthy", "volume": vol, "state": state},
        lambda v=vol, s=state: 0 <= v <= 100 and s in (-1, 1, 2))
    add({"op": "state_label", "state": state}, lambda s=state: potplayer.STATE_LABEL.get(s, "unknown"))

# ---- potplayer: status_shape（patch send/window_title/find_window/self_check） ----
def status_py(title, total, position, state, hwnd, healthy):
    duration = max(0, total)
    pos = max(0, min(position, duration)) if duration else max(0, position)
    percent = round(pos / duration * 100, 2) if duration else 0.0
    return {
        "available": True, "hwnd": hwnd, "title": title,
        "media_name": potplayer.parse_media_name(title),
        "position_ms": pos, "duration_ms": duration,
        "state": potplayer.STATE_LABEL.get(state, "unknown"),
        "state_code": state, "percent": percent, "healthy": healthy,
    }


for title, total, position, state in [
    ("Show - 01.mkv - PotPlayer", 100000, 25000, 2),
    ("Show.mkv - PotPlayer", 0, 5000, 1),
    ("Show.mkv - PotPlayer", -10, -5, -1),
    ("Show.mkv - PotPlayer", 1000, 5000, 2),
]:
    add({"op": "status_shape", "title": title, "total": total, "position": position,
         "state": state, "hwnd": 12345, "healthy": True},
        lambda t=title, tt=total, p=position, s=state: status_py(t, tt, p, s, 12345, True))

# ---- potplayer: play_args（patch potplayer_exe/path.exists 由 Python 侧手工建模） ----
def play_args_py(exe, path, position_ms, use_current):
    args = [exe, path]
    if position_ms and position_ms > 1000:
        args.append(f"/seek={potplayer.format_seek(position_ms)}")
    if use_current:
        args.append("/current")
    args.append("/autoplay")
    return args


for exe_p, path_p, pos, cur in [
    (r"D:\a\Pot.exe", r"D:\v\a.mkv", 0, True),
    (r"D:\a\Pot.exe", r"D:\v\a.mkv", 65000, True),
    (r"D:\a\Pot.exe", r"D:\v\a.mkv", 500, False),
]:
    add({"op": "play_args", "exe": exe_p, "path": path_p, "position_ms": pos, "use_current": cur},
        lambda e=exe_p, p=path_p, m=pos, c=cur: play_args_py(e, p, m, c))

# ---- bluetooth ----
for eid in ("{0.0.0.000000000000}", "{0.0.1.000000000000}", "", "{0.0.0.", "{0.0.2.x"):
    add({"op": "is_render_endpoint", "id": eid}, lambda i=eid: bluetooth._is_render_endpoint(i))
for val in (None, "", "  JBL Flip  ", "Sound"):
    def cfg_py(v=val):
        _g = bluetooth.db.get_setting
        bluetooth.db.get_setting = lambda key, default: v if v is not None else default
        try:
            return bluetooth.configured_name()
        finally:
            bluetooth.db.get_setting = _g
    case = {"op": "configured_name"}
    if val is not None:
        case["value"] = val
    add(case, cfg_py)
add({"op": "error_result", "exc": "RuntimeError"}, lambda: {
    "status": bluetooth.ERROR, "device": "", "action": "",
    "message": "蓝牙设备检测不可用：RuntimeError"})

# probe：注入设备列表，patch _audio
DEVICES = [
    {"id": "{0.0.0.aaa}", "friendly": "JBL Flip 5", "state": "unplugged"},
    {"id": "{0.0.0.bbb}", "friendly": "JBL Flip 5", "state": "active"},
    {"id": "{0.0.1.ccc}", "friendly": "JBL Flip 5 Mic", "state": "active"},
    {"id": "{0.0.0.ddd}", "friendly": "Generic Speaker", "state": "active"},
]
for target, default_id, dev_slice in [
    ("", "", DEVICES),
    ("jbl", "", DEVICES),
    ("JBL", "{0.0.0.bbb}", DEVICES),
    ("JBL", "{0.0.0.ddd}", DEVICES),
    ("JBL", "", [DEVICES[0]]),
    ("NoSuch", "", DEVICES),
    ("Generic", "{0.0.0.ddd}", DEVICES),
]:
    def probe_py(t=target, d=default_id, ds=dev_slice):
        class FakeAudio:
            @staticmethod
            def GetAllDevices():
                from types import SimpleNamespace
                return [SimpleNamespace(**{
                    "id": x["id"], "FriendlyName": x["friendly"], "state": x["state"]
                }) for x in ds]
            @staticmethod
            def GetSpeakers():
                from types import SimpleNamespace
                return SimpleNamespace(id=d)
            @staticmethod
            def SetDefaultDevice(dev_id):
                return True
        _a = bluetooth._audio
        bluetooth._audio = lambda: FakeAudio
        try:
            return bluetooth.probe(t)
        finally:
            bluetooth._audio = _a
    add({"op": "probe", "target": target, "default_id": default_id, "devices": dev_slice}, probe_py)

# ---- fileops ----
PATHS = [
    None, "", "   ", "a.mkv", r"D:\Anime\a.mkv", r"D:\Anime\a.txt",
    r"C:\Windows\System32\a.mkv", r"C:\Program Files\a.mkv",
    r"D:\$RECYCLE.BIN\a.mkv", r"D:\Anime\S01\show.MKV", r"/usr/home/a.mkv",
]
for p in PATHS:
    def fvp_py(path=p):
        ok, reason = file_ops.is_safe_video_path(path)
        return [ok, reason]
    case = {"op": "is_safe_video_path"}
    if p is not None:
        case["path"] = p
    add(case, fvp_py)

from unittest import mock  # noqa: E402

for p, roots, exists in [
    (None, [], True), ("", [], True), ("relative/dir", [], True),
    (r"C:\Windows\System32", [], True), (r"D:\Anime\S01", [], False),
    (r"D:\Anime\S01", [r"D:\Anime"], True), (r"E:\Other", [r"D:\Anime"], True),
    (r"D:\Anime", [r"D:\Anime"], True), (r"D:\AnimeX", [r"D:\Anime"], True),
]:
    def fsd_py(path=p, rs=roots, ex=exists):
        # 注入 resolve/is_dir，让 Python 纯逻辑走与 Rust 相同的 exists 判定。
        with mock.patch.object(Path, "is_dir", autospec=True, return_value=ex), \
             mock.patch.object(Path, "resolve", autospec=True, side_effect=lambda self: self):
            ok, reason = file_ops.is_safe_directory(path, [Path(r) for r in rs])
        return [ok, reason]
    case = {"op": "is_safe_directory", "roots": roots, "exists": exists}
    if p is not None:
        case["path"] = p
    add(case, fsd_py)

# ---- theme ----
for theme in (None, "", "dark", "DARK", " Dark ", "light", "system", "Dark "):
    def dark_py(t=theme):
        return str(t or "").strip().lower() == "dark"
    case = {"op": "is_dark"}
    if theme is not None:
        case["theme"] = theme
    add(case, dark_py)
add({"op": "unsupported"}, lambda: {"ok": False, "error": "当前系统不支持 DWM 标题栏主题"})
add({"op": "no_window"}, lambda: {"ok": False, "error": "找不到主窗口句柄"})
for enabled, dark, hwnd in [(True, True, 123), (False, True, 123), (False, False, 0)]:
    def apply_py(e=enabled, d=dark, h=hwnd):
        return {"ok": bool(e), "dark": d, "hwnd": int(h),
                "error": "" if e else "DWM 沉浸式深色模式不可用"}
    add({"op": "apply_result", "enabled": enabled, "dark": dark, "hwnd": hwnd}, apply_py)


def to_jsonable(x):
    if isinstance(x, Path):
        return str(x)
    if isinstance(x, (list, tuple)):
        return [to_jsonable(i) for i in x]
    if isinstance(x, dict):
        return {str(k): to_jsonable(v) for k, v in x.items()}
    return x


def main():
    payload = "".join(json.dumps(case, ensure_ascii=False) + "\n" for case, _ in cases)
    proc = subprocess.run([str(CLI)], input=payload, capture_output=True, text=True,
                          encoding="utf-8", timeout=180)
    if proc.returncode != 0:
        print("Rust CLI 失败:", proc.stderr[:2000]); sys.exit(2)
    lines = [l for l in proc.stdout.splitlines() if l.strip()]
    if len(lines) != len(cases):
        print(f"行数不匹配: 期望 {len(cases)}, 实际 {len(lines)}"); sys.exit(2)

    mismatches = []
    for (case, expected_fn), line in zip(cases, lines):
        out = json.loads(line)
        if "error" in out:
            mismatches.append({"case": case, "error": out["error"]})
            continue
        rust = out.get("result")
        try:
            py = to_jsonable(expected_fn())
        except Exception as exc:
            mismatches.append({"case": case, "python_exc": repr(exc), "rust": rust})
            continue
        if not close(py, rust):
            mismatches.append({"case": case, "python": py, "rust": rust})

    print(f"magic-native parity 用例总数: {len(cases)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        print("\n=== 前 30 条不一致 ===")
        for m in mismatches[:30]:
            print(json.dumps(m, ensure_ascii=False))
        sys.exit(1)
    print("ALL_NATIVE_PARITY_OK")


if __name__ == "__main__":
    main()
