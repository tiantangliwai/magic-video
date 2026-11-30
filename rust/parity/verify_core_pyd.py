"""验证 app/magic_core.pyd（PyO3 扩展）与纯 Python 解析函数行为一致。
复用 run_core_parity 的样本，逐条对比 dict/list/标量。不碰真实库。
"""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import importer, scanner  # noqa: E402
import run_core_parity as rp  # noqa: E402

_spec = importlib.util.spec_from_file_location("magic_core", ROOT / "app" / "magic_core.pyd")
rust = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rust)

def py_call(op, args):
    return rp.OPS[op](args)

def rs_call(op, args):
    f = getattr(rust, op)
    # None 参数：Rust Option<&str> 接受 None
    return f(*args)

mismatches = []
cases = rp.build_cases()
for op, args in cases:
    try:
        a = rp.to_jsonable(py_call(op, args))
        b = rp.to_jsonable(rs_call(op, args))
    except Exception as e:
        mismatches.append({"op": op, "args": args, "error": f"{type(e).__name__}: {e}"})
        continue
    if not rp.close(a, b):
        mismatches.append({"op": op, "args": args, "python": a, "rust": b})

print(f"core .pyd parity 用例总数: {len(cases)}")
print(f"不一致数: {len(mismatches)}")
if mismatches:
    for m in mismatches[:30]:
        print(m)
    sys.exit(1)
print("ALL_CORE_PYD_PARITY_OK")
