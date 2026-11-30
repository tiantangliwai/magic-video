"""验证 app/magic_native.pyd（PyO3 扩展）与纯 Python 行为一致。
复用 run_native_parity 的样本，逐条对比 dict/list/标量。不碰真实库 / 系统状态。
"""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

import run_native_parity as rp  # noqa: E402

_spec = importlib.util.spec_from_file_location("magic_native", ROOT / "app" / "magic_native.pyd")
rust = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rust)


def rs_call(case):
    op = case["op"]
    if op == "constants":
        return rust.all_constants()
    if op in ("main_command", "daemon_command"):
        return getattr(rust, op)(case["frozen"], case["exe"], case["pythonw"], case["root"])
    if op == "remote_command":
        return rust.remote_command(case["frozen"], case["exe"], case["pythonw"])
    if op == "command_line":
        return rust.command_line(case["parts"])
    if op == "autostart_command":
        return rust.autostart_command(case["frozen"], case["exe"], case["pythonw"], case["root"])
    if op == "py_round_int":
        return rust.py_round_int(case["x"])
    if op == "py_round2":
        return rust.py_round2(case["x"])
    if op == "parse_media_name":
        return rust.parse_media_name(case["title"])
    if op == "format_seek":
        return rust.format_seek(case["ms"])
    if op == "binding":
        return rust.binding(case["action"], case.get("override"))
    if op == "speed_step":
        return rust.speed_step(case.get("override"))
    if op == "speed_plan":
        return rust.speed_plan(case["target"], case["step"])
    if op == "healthy":
        return rust.healthy(case["volume"], case["state"])
    if op == "state_label":
        return rust.state_label(case["state"])
    if op == "status_shape":
        return rust.status_shape(case["title"], case["total"], case["position"],
                                 case["state"], case["hwnd"], case["healthy"])
    if op == "play_args":
        return rust.play_args(case["exe"], case["path"], case["position_ms"], case["use_current"])
    if op == "is_render_endpoint":
        return rust.is_render_endpoint(case["id"])
    if op == "configured_name":
        return rust.configured_name(case.get("value"))
    if op == "error_result":
        return rust.error_result(case["exc"])
    if op == "probe":
        import json
        return rust.probe(case["target"], json.dumps(case["devices"], ensure_ascii=False),
                          case["default_id"])
    if op == "is_safe_video_path":
        return rust.is_safe_video_path(case.get("path"))
    if op == "is_safe_directory":
        return rust.is_safe_directory(case.get("path"), case.get("roots"), case.get("exists", True))
    if op == "is_dark":
        return rust.is_dark(case.get("theme"))
    if op == "unsupported":
        return rust.unsupported()
    if op == "no_window":
        return rust.no_window()
    if op == "apply_result":
        return rust.apply_result(case["enabled"], case["dark"], case["hwnd"])
    raise AssertionError(f"unknown op: {op}")


def main():
    mismatches = []
    for case, expected_fn in rp.cases:
        # constants 的 Rust pyd 只返回精简常量表，单独比对子集。
        if case["op"] == "constants":
            py_all = expected_fn()
            rs_all = rs_call(case)
            for k, v in rs_all.items():
                if not rp.close(py_all.get(k), v):
                    mismatches.append({"op": "constants", "key": k, "python": py_all.get(k), "rust": v})
            continue
        try:
            a = rp.to_jsonable(expected_fn())
            b = rp.to_jsonable(rs_call(case))
        except Exception as exc:
            mismatches.append({"case": case, "error": f"{type(exc).__name__}: {exc}"})
            continue
        if not rp.close(a, b):
            mismatches.append({"case": case, "python": a, "rust": b})

    print(f"native .pyd parity 用例总数: {len(rp.cases)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        for m in mismatches[:30]:
            print(m)
        sys.exit(1)
    print("ALL_NATIVE_PYD_PARITY_OK")


if __name__ == "__main__":
    main()
