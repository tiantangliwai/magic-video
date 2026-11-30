"""验证 app/magic_text.pyd（Rust PyO3 扩展）与纯 Python textmatch.py 行为一致。

复用 run_parity.py 的同一批输入样本，逐条对比两个 Python 侧实现：
- golden：app/textmatch.py（纯 Python，未改动）
- actual：app/magic_text.pyd（Rust 扩展，经 PyO3 暴露）

运行：
    MAGIC_RS_TEXTMATCH=1 python rust/parity/verify_pyd.py

不碰数据库，不改业务代码。
"""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

# golden：显式从文件路径加载纯 Python 实现，绕开 app 包的切换 gate
_spec = importlib.util.spec_from_file_location("py_textmatch", ROOT / "app" / "textmatch.py")
py = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(py)

# actual：直接加载 .pyd（不经 app 包）
_spec2 = importlib.util.spec_from_file_location("magic_text", ROOT / "app" / "magic_text.pyd")
rust = importlib.util.module_from_spec(_spec2)
_spec2.loader.exec_module(rust)

# 复用 parity 样本构造函数（它内部 import 的 app.textmatch 在环境变量开启时是代理，
# 但样本里的 LOOSE_PAIRS 用 normalize 生成 haystack——两边输入一致即可）
import run_parity as rp  # noqa: E402

cases = rp.build_cases()

OPS = {
    "normalize": lambda m, a: m.normalize(a[0]),
    "clean_title": lambda m, a: m.clean_title(a[0]),
    "looks_like_release": lambda m, a: m.looks_like_release(a[0]),
    "query_variants": lambda m, a: m.query_variants(a[0], a[1]),
    "loose_title_hit": lambda m, a: m.loose_title_hit(a[0], a[1]),
    "match_score": lambda m, a: m.match_score(a[0], a[1]),
    "local_hit": lambda m, a: m.local_hit(a[0], a[1]),
}

# 常量一致性
const_checks = [
    ("LOOSE_MIN_CJK", py.LOOSE_MIN_CJK, rust.LOOSE_MIN_CJK),
    ("LOOSE_BIGRAM_COVER", py.LOOSE_BIGRAM_COVER, rust.LOOSE_BIGRAM_COVER),
]

mismatches = []
for op, args in cases:
    fn = OPS[op]
    a = fn(py, args)
    b = fn(rust, args)
    if not rp.close_enough(a, b):
        mismatches.append({"op": op, "args": args, "python": a, "rust": b})

for name, a, b in const_checks:
    if not rp.close_enough(a, b):
        mismatches.append({"op": f"CONST:{name}", "python": a, "rust": b})

print(f"pyd parity 用例总数: {len(cases)} + {len(const_checks)} 常量")
print(f"不一致数: {len(mismatches)}")
if mismatches:
    for m in mismatches[:25]:
        print(m)
    sys.exit(1)
print("ALL_PYD_PARITY_OK")
