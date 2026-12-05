"""全盘快搜独立左侧入口：前端静态契约与「导航 ↔ 视图」一致性。

纯静态检查，不启动窗口、不连数据库、不发网络请求。
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path
from .frontend_source import frontend_js

ROOT = Path(__file__).resolve().parent.parent


class QuickSearchViewTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.js = frontend_js()  # React 源码：导航项是 JSX 渲染，不在构建产物里
        cls.html = cls.js
        cls.css = (ROOT / "web" / "style.css").read_text(encoding="utf-8")

    def test_sidebar_has_dedicated_nav_item(self):
        self.assertIn("['quicksearch', '全盘快搜', 'ni-search']", self.html)
        self.assertIn("data-view={id}", self.html)
        self.assertIn('className={`nav-icon ${icon}`}', self.html)

    def test_nav_icon_has_light_and_dark_colors(self):
        self.assertIn(".ni-search {", self.css)
        self.assertIn('html[data-theme="dark"] .ni-search', self.css)

    def test_nav_views_match_view_meta_and_renderers(self):
        """加导航忘了加视图（或反过来）会直接被这条测试挡住。"""
        nav_block = self.js.split("const NAV:", 1)[1].split("];", 1)[0]
        nav = set(re.findall(r"\['([a-z]+)', '", nav_block))
        meta_block = self.js.split("export const VIEW_META", 1)[1].split("};", 1)[0]
        meta = set(re.findall(r"^\s*([a-z]+):", meta_block, re.M))
        view_block = self.js.split("function renderView(", 1)[1].split("function Shell()", 1)[0]
        views = set(re.findall(r"case '([a-z]+)':", view_block))
        self.assertIn("quicksearch", nav)
        self.assertTrue(nav <= meta, nav - meta)
        self.assertTrue(nav <= views, nav - views)

    def test_quicksearch_has_own_renderer(self):
        self.assertIn("export function QuickSearchView()", self.js)
        self.assertIn('placeholder="输入文件名关键词，回车检索…"', self.js)
        self.assertIn('<div className="list">', self.js)
        self.assertIn('<span className="badge blue"', self.js)
        self.assertIn("call('everything_capabilities')", self.js)

    def test_posters_no_longer_embeds_search_card(self):
        """剧集墙只管封面，全盘快搜不能还留一份重复入口。"""
        src = (ROOT / "web-react/src/views/Posters.tsx").read_text(encoding="utf-8")
        block = src[src.index("export function PostersView()"):]
        self.assertNotIn("everything_search", block)
        self.assertNotIn("esSearch", block)
        self.assertNotIn("QuickSearchView", block)

    def test_search_bindings_still_work(self):
        self.assertIn("<Btn className=\"btn-primary\" onClick={() => void search()}", self.js)
        self.assertIn("onKeyDown={(e) => { if (e.key === 'Enter') void search(); }}", self.js)
        self.assertIn("call<any>('everything_search', keyword, 200)", self.js)
        self.assertIn("playPath(r.path)", self.js)

    def test_settings_button_goes_to_dedicated_view(self):
        self.assertIn("setView('quicksearch')}>去全盘快搜</Btn>", self.js)
        self.assertNotIn("去全盘快搜 / 剧集墙", self.js)


if __name__ == "__main__":
    unittest.main()
