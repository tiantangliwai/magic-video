"""magic-io .pyd 验证：app.magic_io 扩展 vs Python app.listimport / app.backup 纯逻辑。

复用 run_io_parity.CASES 的同一批用例，但改成直接调 .pyd 函数（不经 CLI），
验证 PyO3 绑定层与 CLI 走的是同一份 Rust 实现、且入参/出参转换无损。
全程纯解析函数，不碰库、不联网；顶层装 db_guard 保险。
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import backup, listimport, magic_io as rs  # noqa: E402

# 复用 CLI parity 的用例与 parser-error 规整函数（不触发它的 CLI 执行段）
import run_io_parity as rp  # noqa: E402

PYD = ROOT / "app" / "magic_io.pyd"
if not PYD.exists():
    raise SystemExit(f".pyd 不存在，先编译：{PYD}")

# op → .pyd 函数调用映射
DISPATCH = {
    "detect_format": lambda p: rs.detect_format(p.get("filename"), p.get("text")),
    "to_int": lambda p: rs.to_int(p.get("value")),
    "parse_mal_xml": lambda p: rs.parse_mal_xml(p.get("text")),
    "load_json_items": lambda p: rs.load_json_items(p.get("text")),
    "parse_bangumi_json": lambda p: rs.parse_bangumi_json(p.get("text")),
    "parse_any": lambda p: rs.parse_any(p.get("filename"), p.get("text")),
    "normalize_rows": lambda p: rs.normalize_rows(p.get("raw"), p.get("columns") or []),
    "safe_folder": lambda p: rs.safe_folder(p.get("title")),
}

mismatch = []
for payload, expected_fn in rp.CASES:
    py = expected_fn()
    try:
        rs_val = DISPATCH[payload["op"]](payload)
    except Exception as exc:  # noqa: BLE001
        mismatch.append((payload, py, f"<EXCEPTION {type(exc).__name__}: {exc}>"))
        continue
    # text 分支：.pyd 的 parse_any 返回 delegate 标记，只比 format/delegate。
    if isinstance(py, dict) and py.get("delegate"):
        rs_val = {"format": rs_val.get("format"), "delegate": bool(rs_val.get("delegate_to_python"))}
    # XML 解析失败文案属第三方库细节，按结构对齐。
    if payload["op"] in ("parse_mal_xml", "parse_any"):
        py = rp._scrub_parser_error(py)
        rs_val = rp._scrub_parser_error(rs_val)
    try:
        py_n = json.loads(json.dumps(py, ensure_ascii=False, default=str))
        rs_n = json.loads(json.dumps(rs_val, ensure_ascii=False, default=str))
    except Exception:
        py_n, rs_n = py, rs_val
    if py_n != rs_n:
        mismatch.append((payload, py_n, rs_n))

print(f"magic-io .pyd 验证用例总数: {len(rp.CASES)}")
print(f"不一致数: {len(mismatch)}")
for payload, py, rs_val in mismatch[:15]:
    print("---")
    print("CASE:", json.dumps(payload, ensure_ascii=False)[:200])
    print("PY :", json.dumps(py, ensure_ascii=False, default=str)[:600])
    print("RS :", json.dumps(rs_val, ensure_ascii=False, default=str)[:600])
if mismatch:
    sys.exit(1)
print("ALL_OK")
