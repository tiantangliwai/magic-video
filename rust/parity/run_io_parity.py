"""magic-io 跨语言对拍：Rust CLI vs Python app.listimport / app.backup 纯逻辑。

全程纯解析函数，不碰库、不联网；顶层装 db_guard 保险。
用例定义（CASES / _scrub_parser_error）可被 verify_io_pyd.py 复用。
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from tests import db_guard  # noqa: E402

db_guard.install()

from app import backup, listimport  # noqa: E402

CLI = ROOT / "rust" / "target" / "debug" / "io_parity_cli.exe"

CASES = []


def add(payload, expected_fn):
    CASES.append((payload, expected_fn))


def _scrub_parser_error(obj):
    """XML 解析错误文案由第三方解析器给出（Python=expat，Rust=roxmltree），
    逐字文案不属于业务语义。统一成占位前缀，但保留 ok/records/warnings 条数结构。"""
    if isinstance(obj, dict) and isinstance(obj.get("warnings"), list):
        obj = dict(obj)
        obj["warnings"] = [
            "XML 解析失败：<parser>" if isinstance(w, str) and w.startswith("XML 解析失败：") else w
            for w in obj["warnings"]
        ]
    return obj


# ---- detect_format ----
for fname, text in [
    ("animelist.xml", ""), ("", "<?xml version='1.0'?><myanimelist></myanimelist>"),
    ("", "<myanimelist><anime/></myanimelist>"), ("data.json", ""),
    ("", '{"data": []}'), ("", "[1,2,3]"), ("list.txt", "已下载：\nA\n"),
    ("", ""), ("X.XML", ""), ("X.JSON", ""), ("weird.xml.txt", "plain"),
]:
    add({"op": "detect_format", "filename": fname, "text": text},
        lambda f=fname, t=text: listimport.detect_format(f, t))

# ---- to_int ----
for value in [None, "", " 12 ", "12.9", "-3.7", "abc", 5, 5.9, True, False, "１２", "1e3", "  ", "0"]:
    add({"op": "to_int", "value": value}, lambda v=value: listimport._to_int(v))

# ---- parse_mal_xml ----
MAL_XML = """<?xml version="1.0" encoding="UTF-8"?>
<myanimelist>
  <anime>
    <series_animedb_id>5114</series_animedb_id>
    <series_title>Fullmetal Alchemist: Brotherhood</series_title>
    <series_episodes>64</series_episodes>
    <my_watched_episodes>64</my_watched_episodes>
    <my_score>9</my_score>
    <my_status>Completed</my_status>
  </anime>
  <anime>
    <series_title>葬送的芙莉莲</series_title>
    <series_episodes>28</series_episodes>
    <my_watched_episodes>12</my_watched_episodes>
    <my_status>Watching</my_status>
  </anime>
  <anime>
    <series_episodes>12</series_episodes>
    <my_watched_episodes>3</my_watched_episodes>
  </anime>
  <anime>
    <series_title>Plan Only</series_title>
    <my_watched_episodes>0</my_watched_episodes>
    <my_status>Plan to Watch</my_status>
  </anime>
</myanimelist>
"""
MAL_BAD = "<?xml version='1.0'?><broken><anime></myanimelist>"
MAL_EMPTY = "<?xml version='1.0'?><myanimelist><user></user></myanimelist>"
for text in [MAL_XML, MAL_BAD, MAL_EMPTY, ""]:
    add({"op": "parse_mal_xml", "text": text}, lambda t=text: listimport.parse_mal_xml(t))

# ---- load_json_items ----
JSON_SAMPLES = [
    '[{"name":"A"},{"name":"B"}]',
    '{"data":[{"name":"A"}]}',
    '{"name":"Solo"}',
    '{"items": [{"name": "X"}], "other": 1}',
    '{"name":"A"}\n{"name":"B"}\n',
    '[{"name":"A"},{"name":"B"},]\n',
    '  ',
    'not json at all',
    '{"list": []}',
]
for text in JSON_SAMPLES:
    add({"op": "load_json_items", "text": text}, lambda t=text: listimport._load_json_items(t))

# ---- parse_bangumi_json ----
BGM_JSON = json.dumps([
    {"subject": {"id": 1, "name": "葬送的芙莉莲", "name_cn": "葬送的芙莉莲", "eps": 28},
     "ep_status": 12, "status": 2, "rating": 8},
    {"subject": {"id": 2, "name": "Fullmetal Alchemist", "name_cn": "钢之炼金术师", "eps": 64},
     "ep_status": 64, "status": 3, "rating": 10},
    {"subject": {"name": "", "eps": 12}, "ep_status": 5, "status": 1},
    {"status": 4, "ep_status": 0},
], ensure_ascii=False)
BGM_JSONL = '\n'.join([
    json.dumps({"subject": {"id": 3, "name": "A", "eps": 12}, "ep_status": 3, "status": 2}, ensure_ascii=False),
    json.dumps({"subject": {"id": 4, "name": "B", "name_cn": "乙", "eps": 24}, "ep_status": 24, "status": 3}, ensure_ascii=False),
])
for text in [BGM_JSON, BGM_JSONL, "[]", "not json", '{"data": []}', '{"name":"Solo","eps":1,"ep_status":1,"status":2}']:
    add({"op": "parse_bangumi_json", "text": text}, lambda t=text: listimport.parse_bangumi_json(t))

# ---- parse_any（仅 mal/xml/json 分支；text 分支 Rust 返回 delegate 标记，单独核对） ----
for fname, text in [("animelist.xml", MAL_XML), ("", '{"data":[{"name":"A"}]}'), ("list.txt", "已下载：\nA\n")]:
    if fname == "list.txt":
        # text 分支：Rust 只判定 format 并打 delegate 标记，records 交给 Python 代理。
        # 期望里带 "delegate" 键，比较时只比 format/delegate。
        add({"op": "parse_any", "filename": fname, "text": text},
            lambda f=fname, t=text: {"format": listimport.parse_any(f, t)["format"], "delegate": True})
    else:
        add({"op": "parse_any", "filename": fname, "text": text},
            lambda f=fname, t=text: {k: v for k, v in listimport.parse_any(f, t).items() if k != "delegate_to_python"})

# ---- backup 纯函数 ----
for raw, columns in [
    ([{"a": 1, "b": 2}, {"a": 3, "c": 4}], ["a", "b", "c"]),
    ("not a list", ["a"]),
    ([{"x": 1}, {}, {"x": None, "y": "z"}], ["x", "y"]),
    ([], ["a"]),
    ([["not dict"]], ["a"]),
]:
    def py_norm(r=raw, c=columns):
        used, values = backup._normalize_rows(r, c)
        return {"used": used, "values": [list(v) for v in values]}
    add({"op": "normalize_rows", "raw": raw, "columns": columns}, py_norm)

for title in ["普通作品", "A/B:C*D?E\"F<G>H|I", "  ", "剧场版：Re:Zero", "..", "a\\b\\c"]:
    add({"op": "safe_folder", "title": title}, lambda t=title: backup._safe_folder(t))


def main():
    if not CLI.exists():
        raise SystemExit(f"CLI 不存在，先编译：{CLI}")
    # ---- 执行对拍 ----
    proc = subprocess.Popen(
        [str(CLI)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True, encoding="utf-8",
    )
    inputs = "\n".join(json.dumps(p, ensure_ascii=False) for p, _ in CASES) + "\n"
    out, err = proc.communicate(inputs, timeout=120)
    if proc.returncode != 0:
        raise SystemExit(f"CLI 退出码 {proc.returncode}: {err}")

    lines = [l for l in out.splitlines() if l.strip()]
    if len(lines) != len(CASES):
        raise SystemExit(f"结果条数不符：期望 {len(CASES)}，得到 {len(lines)}\nSTDERR: {err}")

    mismatch = []
    for (payload, expected_fn), line in zip(CASES, lines):
        rs_val = json.loads(line)
        py = expected_fn()
        # text 分支：期望结果带 "delegate" 标记，Rust 只比 format/delegate，records 交 Python。
        if isinstance(py, dict) and py.get("delegate"):
            rs_val = {"format": rs_val.get("format"), "delegate": bool(rs_val.get("delegate_to_python"))}
        # XML 解析失败文案属第三方库细节，按结构对齐即可。
        if payload["op"] in ("parse_mal_xml", "parse_any"):
            py, rs_val = _scrub_parser_error(py), _scrub_parser_error(rs_val)
        try:
            py_n = json.loads(json.dumps(py, ensure_ascii=False, default=str))
            rs_n = json.loads(json.dumps(rs_val, ensure_ascii=False, default=str))
        except Exception:
            py_n, rs_n = py, rs_val
        if py_n != rs_n:
            mismatch.append((payload, py_n, rs_n))

    print(f"magic-io parity 用例总数: {len(CASES)}")
    print(f"不一致数: {len(mismatch)}")
    for payload, py, rs_val in mismatch[:15]:
        print("---")
        print("CASE:", json.dumps(payload, ensure_ascii=False)[:200])
        print("PY :", json.dumps(py, ensure_ascii=False, default=str)[:600])
        print("RS :", json.dumps(rs_val, ensure_ascii=False, default=str)[:600])
    if mismatch:
        sys.exit(1)
    print("ALL_OK")


if __name__ == "__main__":
    main()
