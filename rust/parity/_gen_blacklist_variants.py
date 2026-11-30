"""从 app/blacklist.py 提取 _VARIANTS / _SEP_CHARS，生成 Rust 常量文件。

这是迁移期的一次性生成脚本，保留在仓库里作为可复现的证据。
"""
import ast
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
src = (ROOT / "app" / "blacklist.py").read_text(encoding="utf-8")
tree = ast.parse(src)

variants = None
sep = None
for node in tree.body:
    if isinstance(node, ast.Assign):
        for t in node.targets:
            if isinstance(t, ast.Name) and t.id == "_VARIANTS":
                variants = ast.literal_eval(node.value)
            if isinstance(t, ast.Name) and t.id == "_SEP_CHARS":
                sep = ast.literal_eval(node.value)
assert variants is not None and sep is not None

def esc(s: str) -> str:
    return s.replace("\\", "\\\\").replace('"', '\\"')

lines = [
    "//! 从 app/blacklist.py 的 _VARIANTS / _SEP_CHARS 自动提取，勿手工编辑。",
    "//! 生成脚本：rust/parity/_gen_blacklist_variants.py",
    "pub static VARIANTS: &[(&str, &str)] = &[",
]
for k, v in variants.items():
    lines.append(f'    ("{esc(k)}", "{esc(v)}"),')
lines.append("];")
lines.append("")
lines.append("pub static SEP_CHARS: &[char] = &[")
lines.append("    " + ", ".join("'\\u{%04x}'" % ord(c) for c in sep) + ",",)
lines.append("];")

out = ROOT / "rust" / "crates" / "magic-blacklist" / "src" / "variants.rs"
out.write_text("\n".join(lines) + "\n", encoding="utf-8")
print(f"variants={len(variants)} sep={len(sep)} -> {out}")
