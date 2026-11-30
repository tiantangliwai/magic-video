"""验证 app/magic_bridge.pyd（PyO3 扩展）与 Python 契约层行为一致。
复用 run_bridge_parity 的样本，逐条对比。不碰真实库 / sidecar / 网络。
"""
from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

import run_bridge_parity as rp  # noqa: E402

_spec = importlib.util.spec_from_file_location("magic_bridge", ROOT / "app" / "magic_bridge.pyd")
rust = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rust)


def rs_call(case):
    op = case["op"]
    if op == "is_allowed":
        return rust.is_allowed(case["name"])
    if op == "is_read":
        return rust.is_read(case["name"])
    if op == "is_write":
        return rust.is_write(case["name"])
    if op == "all_sorted":
        return rust.all_sorted()
    if op == "read_sorted":
        return rust.read_sorted()
    if op == "write_sorted":
        return rust.write_sorted()
    if op == "sanitize_app_info":
        return rust.sanitize_app_info(json.dumps(case["info"], ensure_ascii=False))
    if op == "sanitize_settings":
        return rust.sanitize_settings(json.dumps(case["settings"], ensure_ascii=False))
    if op == "authorize":
        return rust.authorize(case["name"], case["implemented"])
    if op == "wrap_result":
        return rust.wrap_result(case["name"], json.dumps(case["result"], ensure_ascii=False))
    if op == "wrap_type_error":
        return rust.wrap_type_error(case["detail"])
    if op == "wrap_exception":
        return rust.wrap_exception(case["detail"])
    if op == "bridge_call":
        return rust.bridge_call(
            case["name"], case["implemented"], case["exec"],
            json.dumps(case["result"], ensure_ascii=False) if "result" in case else None,
            case.get("detail", ""),
        )
    raise AssertionError(f"unknown op: {op}")


def main():
    mismatches = []
    for case, expected_fn in rp.cases:
        try:
            a = rp.to_jsonable(expected_fn())
            b = rp.to_jsonable(rs_call(case))
        except Exception as exc:
            mismatches.append({"case": case, "error": f"{type(exc).__name__}: {exc}"})
            continue
        if not rp.close(a, b):
            mismatches.append({"case": case, "python": a, "rust": b})

    print(f"bridge .pyd parity 用例总数: {len(rp.cases)}")
    print(f"不一致数: {len(mismatches)}")
    if mismatches:
        for m in mismatches[:30]:
            print(m)
        sys.exit(1)
    print("ALL_BRIDGE_PYD_PARITY_OK")


if __name__ == "__main__":
    main()
