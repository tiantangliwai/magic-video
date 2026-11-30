"""验证 app/magic_tree.pyd（PyO3 扩展）与纯 Python library_tree.build_tree 一致。
复用 run_tree_parity 的 51 条样本；不碰真实库。
"""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from app import library_tree  # noqa: E402
import run_tree_parity as rp  # noqa: E402

PYD = ROOT / "app" / "magic_tree.pyd"
if not PYD.exists():
    print(f"ERROR: 未找到 {PYD}")
    sys.exit(2)

_spec = importlib.util.spec_from_file_location("magic_tree", PYD)
rust = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rust)

mismatches = []
for mode, rows, dirs in rp.CASES:
    py = rp.normalize(library_tree.build_tree(rows, mode, dirs, None))
    rs = rp.normalize(rust.build_tree(rows, mode, dirs, {}))
    if py != rs:
        diff = None
        def walk(a, b, path=""):
            global diff
            if diff:
                return
            if isinstance(a, dict) and isinstance(b, dict):
                for k in set(a) | set(b):
                    if k not in a or k not in b:
                        diff = f"{path}.{k}: 缺失"
                        return
                    walk(a[k], b[k], f"{path}.{k}")
            elif isinstance(a, list) and isinstance(b, list):
                if len(a) != len(b):
                    diff = f"{path}: len {len(a)} vs {len(b)}"
                    return
                for i, (x, y) in enumerate(zip(a, b)):
                    walk(x, y, f"{path}[{i}]")
            elif a != b:
                diff = f"{path}: {a!r} vs {b!r}"
        walk(py, rs, "")
        mismatches.append({"mode": mode, "rows": len(rows), "diff": diff, "py": py, "rs": rs})

print(f"tree .pyd parity 用例总数: {len(rp.CASES)}")
print(f"不一致数: {len(mismatches)}")
if mismatches:
    for m in mismatches[:8]:
        print(f"\n--- mode={m['mode']} rows={m['rows']} diff={m['diff']} ---")
        print("PY:", __import__("json").dumps(m["py"], ensure_ascii=False)[:1500])
        print("RS:", __import__("json").dumps(m["rs"], ensure_ascii=False)[:1500])
    sys.exit(1)
print("ALL_TREE_PYD_PARITY_OK")
