"""magic-bridge 跨语言 parity：app/remote_server.py 的契约层 vs Rust CLI。

对拍范围（全部纯逻辑，不碰真实库 / sidecar / 网络）：
- ALLOWED_METHODS / READ_METHODS / WRITE_METHODS 白名单
- sanitize_app_info 脱敏
- call_api 里 get_settings 的二次兜底 pop
- call_api 的 {ok,result,error} 封装与 TypeError / Exception 前缀
不实例化 Api、不调用任何业务方法。
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import remote_server as rs  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "bridge_parity_cli.exe"
if not CLI.exists():
    print(f"ERROR: 未找到 {CLI}，请先 cargo build -p magic-bridge --bin bridge_parity_cli")
    sys.exit(2)


def close(a, b):
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(float(a) - float(b)) < 1e-9
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(close(x, y) for x, y in zip(a, b))
    return a == b


cases = []  # (case_dict, python_expected_callable)


def add(case, expected):
    cases.append((case, expected))


# ---- 白名单：逐方法对拍 is_allowed/is_read/is_write ----
ALL_NAMES = sorted(rs.ALLOWED_METHODS)
DENIED = [
    "", "set_cover", "play_file", "play_embedded", "player_control", "delete_local_files",
    "start_daemon", "stop_daemon", "choose_import_file", "choose_image_file", "open_url",
    "web_search", "everything_open", "obsidian_sync", "import_backup", "export_backup",
    "scan_now", "add_directory", "get_stats ", "GET_STATS",
]
for name in ALL_NAMES + DENIED:
    add({"op": "is_allowed", "name": name}, lambda n=name: n in rs.ALLOWED_METHODS)
    add({"op": "is_read", "name": name}, lambda n=name: n in rs.READ_METHODS)
    add({"op": "is_write", "name": name}, lambda n=name: n in rs.WRITE_METHODS)

add({"op": "all_sorted"}, lambda: sorted(rs.ALLOWED_METHODS))
add({"op": "read_sorted"}, lambda: sorted(rs.READ_METHODS))
add({"op": "write_sorted"}, lambda: sorted(rs.WRITE_METHODS))

# ---- sanitize_app_info ----
APP_INFOS = [
    {"version": "0.1.9", "theme": "dark", "poster_columns": 5,
     "db_path": "D:/magicvideo/library.db", "python": "C:/python.exe", "remote_token": "secret"},
    {"version": "0.1.8", "theme": "", "poster_columns": "4", "app_dir": "D:/secret"},
    {"theme": "light"},
    {},
    {"version": "x", "theme": "system", "poster_columns": -1},
]
for info in APP_INFOS:
    add({"op": "sanitize_app_info", "info": info}, lambda i=info: rs.sanitize_app_info(i))


def settings_strip_py(settings):
    result = dict(settings)
    for key in ("db_path", "autostart_command", "app_dir", "potplayer", "python", "remote_token"):
        result.pop(key, None)
    return result


SETTINGS = [
    {"db_path": "D:/m/library.db", "autostart_command": "cmd", "app_dir": "D:/app",
     "potplayer": "P", "python": "py", "remote_token": "tok", "theme": "dark", "poster_columns": 5},
    {"theme": "light", "foo": "bar"},
    {},
]
for s in SETTINGS:
    add({"op": "sanitize_settings", "settings": s}, lambda v=s: settings_strip_py(v))

# ---- authorize（白名单 + 实现判定）----
for name in ["get_stats", "mark_watched", "set_cover", "", "unknown_method"]:
    for implemented in (True, False):
        def auth_py(n=name, imp=implemented):
            if n not in rs.ALLOWED_METHODS:
                return {"ok": False, "error": f"方法未授权或不存在：{n}"}
            if not imp:
                return {"ok": False, "error": f"方法未实现：{n}"}
            return {"ok": True}
        add({"op": "authorize", "name": name, "implemented": implemented}, auth_py)

# ---- wrap_result（含脱敏）----
for name, result in [
    ("get_stats", {"total": 10, "ok": True}),
    ("get_app_info", {"version": "0.1.9", "theme": "dark", "poster_columns": 5, "db_path": "secret"}),
    ("get_settings", {"theme": "dark", "remote_token": "tok", "db_path": "secret", "x": 1}),
    ("mark_watched", {"ok": True, "completed": 1}),
]:
    def wrap_py(n=name, r=result):
        final = r
        if n == "get_app_info" and isinstance(r, dict):
            final = rs.sanitize_app_info(r)
        elif n == "get_settings" and isinstance(r, dict):
            final = dict(r)
            for key in ("db_path", "autostart_command", "app_dir", "potplayer", "python", "remote_token"):
                final.pop(key, None)
        return {"ok": True, "result": final}
    add({"op": "wrap_result", "name": name, "result": result}, wrap_py)

# ---- 异常前缀 ----
for detail in ["missing arg", "bad id", "参数 x 错误"]:
    add({"op": "wrap_type_error", "detail": detail},
        lambda d=detail: {"ok": False, "error": f"参数不匹配：{d}"})
    add({"op": "wrap_exception", "detail": detail},
        lambda d=detail: {"ok": False, "error": f"调用失败：{d}"})

# ---- bridge_call 组合 ----
for name, implemented, kind, result, detail in [
    ("get_stats", True, "ok", {"ok": True, "total": 1}, ""),
    ("get_stats", True, "type", None, "boom"),
    ("get_stats", True, "exception", None, "kaboom"),
    ("set_cover", True, "ok", {"ok": True}, ""),
    ("get_app_info", True, "ok", {"version": "0.1.9", "theme": "dark", "poster_columns": 5, "db_path": "x"}, ""),
    ("get_settings", True, "ok", {"theme": "dark", "remote_token": "t"}, ""),
    ("get_stats", False, "ok", {"ok": True}, ""),
]:
    def bridge_py(n=name, imp=implemented, k=kind, r=result, d=detail):
        if n not in rs.ALLOWED_METHODS:
            return {"ok": False, "error": f"方法未授权或不存在：{n}"}
        if not imp:
            return {"ok": False, "error": f"方法未实现：{n}"}
        if k == "ok":
            final = r
            if n == "get_app_info" and isinstance(r, dict):
                final = rs.sanitize_app_info(r)
            elif n == "get_settings" and isinstance(r, dict):
                final = dict(r)
                for key in ("db_path", "autostart_command", "app_dir", "potplayer", "python", "remote_token"):
                    final.pop(key, None)
            return {"ok": True, "result": final}
        if k == "type":
            return {"ok": False, "error": f"参数不匹配：{d}"}
        return {"ok": False, "error": f"调用失败：{d}"}
    case = {"op": "bridge_call", "name": name, "implemented": implemented, "exec": kind}
    if kind == "ok":
        case["result"] = result
    else:
        case["detail"] = detail
    add(case, bridge_py)


def to_jsonable(x):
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

    print(f"magic-bridge parity 用例总数: {len(cases)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        print("\n=== 前 30 条不一致 ===")
        for m in mismatches[:30]:
            print(json.dumps(m, ensure_ascii=False))
        sys.exit(1)
    print("ALL_BRIDGE_PARITY_OK")


if __name__ == "__main__":
    main()
