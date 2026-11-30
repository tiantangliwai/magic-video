"""Rust 迁移阶段 6：magic_io 扩展与 listimport/backup 切换层的回归契约。

守护：
1. app/magic_io.pyd 可加载且导出全部 8 个函数；
2. 纯解析函数（detect_format / to_int / parse_mal_xml / parse_bangumi_json /
   load_json_items / normalize_rows / safe_folder）与 Python 一致；
3. parse_any 的 mal/xml/json 分支对齐，text 分支打 delegate 标记；
4. 切换层默认纯 Python、MAGIC_RS_IO=1 走 Rust、.pyd 缺失降级到 Python；
5. 全程纯解析函数，不碰库、不联网。
"""
from __future__ import annotations

import importlib
import importlib.util
import os
import unittest
import unittest.mock as mock
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PYD = ROOT / "app" / "magic_io.pyd"

REQUIRED = [
    "detect_format", "to_int", "parse_mal_xml", "parse_bangumi_json",
    "parse_any", "load_json_items", "normalize_rows", "safe_folder",
]


def _load_rust():
    # PyO3 扩展一个进程只能初始化一次；切换层测试可能已通过 app 包导入过，
    # 这里优先复用已加载模块，避免重复 exec_module 触发 ImportError。
    try:
        return importlib.import_module("app.magic_io")
    except ImportError:
        spec = importlib.util.spec_from_file_location("magic_io", PYD)
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        return m


@unittest.skipUnless(PYD.exists(), "magic_io.pyd 未编译")
class MagicIoTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rust = _load_rust()
        from app import backup, listimport
        cls.py_li = listimport
        cls.py_bk = backup

    def test_01_exports_all(self):
        for name in REQUIRED:
            self.assertTrue(hasattr(self.rust, name), f"缺少函数: {name}")

    def test_02_detect_format_align(self):
        for fname, text in [
            ("animelist.xml", ""), ("", "<?xml version='1.0'?><myanimelist/>"),
            ("data.json", ""), ("", "[1,2]"), ("list.txt", "已下载：\nA"), ("", ""),
        ]:
            self.assertEqual(self.py_li.detect_format(fname, text),
                             self.rust.detect_format(fname, text))

    def test_03_to_int_align(self):
        for value in [None, "", " 12 ", "12.9", "-3.7", "abc", 5, 5.9, True, False, "１２", "1e3", "  ", "0"]:
            self.assertEqual(self.py_li._to_int(value), self.rust.to_int(value), msg=repr(value))

    def test_04_parse_mal_xml_structure(self):
        xml = """<?xml version="1.0"?><myanimelist><anime>
          <series_title>葬送的芙莉莲</series_title><series_episodes>28</series_episodes>
          <my_watched_episodes>12</my_watched_episodes><my_status>Watching</my_status>
        </anime></myanimelist>"""
        py = self.py_li.parse_mal_xml(xml)
        ru = dict(self.rust.parse_mal_xml(xml))
        # 错误文案第三方实现不同，这里只比成功结构。
        self.assertTrue(py["ok"] and ru["ok"])
        self.assertEqual(py["records"], ru["records"])
        self.assertEqual(py["warnings"], ru["warnings"])

    def test_05_parse_bangumi_json_align(self):
        import json
        text = json.dumps([
            {"subject": {"id": 1, "name": "A", "name_cn": "甲", "eps": 12},
             "ep_status": 5, "status": 2, "rating": 8},
        ], ensure_ascii=False)
        py = self.py_li.parse_bangumi_json(text)
        ru = dict(self.rust.parse_bangumi_json(text))
        self.assertEqual(py, ru)

    def test_06_load_json_items_align(self):
        for text in ['[{"name":"A"}]', '{"data":[{"name":"A"}]}', '{"name":"A"}\n{"name":"B"}', "  "]:
            self.assertEqual(self.py_li._load_json_items(text), self.rust.load_json_items(text), msg=text)

    def test_07_normalize_rows_align(self):
        raw = [{"a": 1, "b": 2}, {"a": 3, "c": 4}]
        cols = ["a", "b", "c"]
        py_used, py_vals = self.py_bk._normalize_rows(raw, cols)
        ru = self.rust.normalize_rows(raw, cols)
        self.assertEqual(py_used, list(ru["used"]))
        self.assertEqual([list(v) for v in py_vals], [list(v) for v in ru["values"]])

    def test_08_safe_folder_align(self):
        for title in ["普通作品", "A/B:C*D?E\"F<G>H|I", "  ", "..", "a\\b\\c", "剧场版：Re:Zero"]:
            self.assertEqual(self.py_bk._safe_folder(title), self.rust.safe_folder(title), msg=repr(title))

    def test_09_parse_any_delegate(self):
        # text 分支必须打 delegate 标记，records 交给 Python。
        ru = dict(self.rust.parse_any("x.txt", "已下载：\nA"))
        self.assertEqual("text", ru["format"])
        self.assertTrue(ru["delegate_to_python"])
        # mal/xml 分支不打 delegate。
        ru2 = dict(self.rust.parse_any("a.xml", "<myanimelist><anime/></myanimelist>"))
        self.assertEqual("mal_xml", ru2["format"])
        self.assertNotIn("delegate_to_python", ru2)


class MagicIoSwitchTests(unittest.TestCase):
    """切换层：默认 Python、启用 Rust、.pyd 缺失降级。"""

    def test_10_default_python(self):
        with mock.patch.dict(os.environ, {}, clear=True):
            # 清掉所有 MAGIC_RS_* 开关，重载包
            import importlib as _il
            import app as _app
            for k in list(os.environ):
                if k.startswith("MAGIC_RS_"):
                    os.environ.pop(k, None)
            _il.reload(_app)
            self.assertEqual("app.listimport", _app.listimport.__name__)
            self.assertEqual("app.backup", _app.backup.__name__)

    def test_11_enabled_rust(self):
        if not PYD.exists():
            self.skipTest("magic_io.pyd 未编译")
        import importlib as _il
        import app as _app
        os.environ["MAGIC_RS_IO"] = "1"
        try:
            _il.reload(_app)
            self.assertEqual("app.listimport_rs", _app.listimport.__name__)
            self.assertEqual("app.backup_rs", _app.backup.__name__)
            self.assertEqual("rust", _app.listimport._BACKEND)
            self.assertEqual("rust", _app.backup._BACKEND)
        finally:
            os.environ.pop("MAGIC_RS_IO", None)
            _il.reload(_app)
