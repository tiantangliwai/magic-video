"""Rust 迁移阶段 6：Api 中 5 个只读方法的可回滚代理（magic-service）。

不修改 api.py 的方法体；通过 ``patch(Api)`` 在运行时把下列方法替换为 Rust 版：
- get_versions / get_stats / get_history / get_watch_stats / get_watch_calendar
- get_work_meta / get_episode_review / get_watched_list / get_directories / scrape_cache_stats
- get_media_files
- get_completed / get_continue_watching（主体 SQL + blacklist 过滤走 Rust，
  树依赖的 _attach_work_titles / _completed_followups 仍走 Python）
- get_media_files_page（_media_filters + 主体 SQL + blacklist + 分页元数据走 Rust；
  缓存 / _attach_versions / 树 / 封面解析仍走 Python）
- get_media_tree（_media_filters + 主体 SQL + blacklist 走 Rust；
  树构建 / 剪枝 / 双缓存 / 目录 / work_labels 仍走 Python）

默认（未设 MAGIC_RS_SERVICE）调用 ``patch`` 是个 no-op，生产零影响。
设置 MAGIC_RS_SERVICE=1 且 magic_service.pyd 存在时才替换；.pyd 缺失自动降级。
blacklist state 由 Python 侧按 (DB_PATH, write_count) 缓存注入（复用 blacklist._state），
now 日期用真实 datetime.now()——代理与 Python 版同进程，边界天然一致。
"""
from __future__ import annotations

import os
from datetime import datetime

from . import blacklist, config, db

_rust = None
_PATCHED = False
_ORIGINAL = {}  # 保存被 patch 的 Python 原方法，供封面筛选等复杂分支降级

if os.environ.get("MAGIC_RS_SERVICE") == "1":
    try:
        from . import magic_service as _candidate

        if hasattr(_candidate, "get_stats") and hasattr(_candidate, "media_tree_rows"):
            _rust = _candidate
    except (ImportError, OSError):
        _rust = None


def _state() -> dict:
    """blacklist._state() 的 dict → Rust State 需要的 4 字段。"""
    s = blacklist._state()
    return {
        "keywords": s["keywords"],
        "norm": s["norm"],
        "paths": s["paths"],
        "enabled": s["enabled"],
    }


def _path() -> str:
    return str(config.DB_PATH)


def patch(api_cls) -> None:
    """把 api_cls 的 5 个只读方法替换为 Rust 版（幂等，默认 no-op）。"""
    global _PATCHED
    if _rust is None or _PATCHED:
        return
    _PATCHED = True

    def get_versions(self, file_id):
        return dict(_rust.get_versions(_path(), int(file_id)))

    def get_stats(self):
        return dict(_rust.get_stats(_path(), _state()))

    def get_history(self, limit=100):
        return list(_rust.get_history(_path(), int(limit), str(db.get_setting("title_lang_pref", "cn") or "cn"), _state()))

    def get_watch_stats(self, days=30):
        return dict(_rust.get_watch_stats(
            _path(), int(days), str(db.get_setting("title_lang_pref", "cn") or "cn"),
            _state(), datetime.now().strftime("%Y-%m-%d %H:%M:%S"),
        ))

    def get_watch_calendar(self, month=""):
        return dict(_rust.get_watch_calendar(
            _path(), str(month or ""), str(db.get_setting("title_lang_pref", "cn") or "cn"),
            _state(), datetime.now().strftime("%Y-%m-%d %H:%M:%S"),
        ))

    def get_work_meta(self, work_keys=None):
        return dict(_rust.get_work_meta(_path(), [str(k) for k in (work_keys or [])]))

    def get_episode_review(self, limit=200):
        return dict(_rust.get_episode_review(
            _path(), int(limit or 200), str(db.get_setting("title_lang_pref", "cn") or "cn"), _state(),
        ))

    def get_watched_list(self, limit=500, keyword=""):
        try:
            size = int(limit)
        except (TypeError, ValueError):
            size = 500
        return list(_rust.get_watched_list(_path(), size, str(keyword or ""), _state()))

    def get_directories(self):
        return list(_rust.get_directories(_path()))

    def scrape_cache_stats(self):
        return dict(_rust.scrape_cache_stats(_path(), datetime.now().strftime("%Y-%m-%d %H:%M:%S")))

    def get_media_files(self, keyword="", limit=300):
        return list(_rust.get_media_files(
            _path(), str(keyword or ""), int(limit),
            str(db.get_setting("title_lang_pref", "cn") or "cn"), _state(),
        ))

    def get_completed(self, limit=50):
        # 主体 SQL + blacklist 过滤走 Rust；work_title 补全过程保留 Python
        # （依赖 get_media_tree 缓存对象 + 异常吞噬语义）。
        rows = list(_rust.get_completed(
            _path(), int(limit), str(db.get_setting("title_lang_pref", "cn") or "cn"), _state(),
        ))
        return self._attach_work_titles(rows)

    def get_continue_watching(self, limit=50):
        # size 由 Python 算好（Rust 不做二次钳制）；seen/sort/slice 必须在
        # _completed_followups 之后、_attach_work_titles 之前，全部留 Python。
        size = max(1, int(limit or 50))
        rows = list(_rust.get_continue_watching_rows(
            _path(), size, str(db.get_setting("title_lang_pref", "cn") or "cn"), _state(),
        ))
        seen = {str(r.get("display_title") or r.get("filename") or "").strip() for r in rows}
        rows.extend(self._completed_followups(size, seen))
        rows.sort(key=lambda r: str(r.get("last_played_at") or ""), reverse=True)
        return self._attach_work_titles(rows[:size])

    def get_media_files_page(self, options=None):
        from . import api as api_mod
        opt = options or {}
        # 缓存键用原始 opt（未归一化）——必须在解析 page/size 之前取
        import json as _json
        cache_key = ("files", _json.dumps(opt, sort_keys=True, ensure_ascii=False), api_mod._db_signature())
        cached = api_mod._cache_get(cache_key)
        if cached is not None:
            return cached
        try:
            page = max(1, int(opt.get("page") or 1))
        except (TypeError, ValueError):
            page = 1
        try:
            size = int(opt.get("page_size", 200))
        except (TypeError, ValueError):
            size = 200
        # 封面筛选（with_cover/no_cover）依赖树 + 封面解析 IO，收益低，降级 Python 原路径
        if str(opt.get("match_state") or "").strip().lower() in ("with_cover", "no_cover"):
            return _ORIGINAL.get("get_media_files_page")(self, options)
        result = dict(_rust.media_files_page_rows(
            _path(), opt, str(db.get_setting("title_lang_pref", "cn") or "cn"),
            _state(), page, size, None,
        ))
        api_mod._attach_versions(result["rows"])
        result["ok"] = True
        result["matched"] = self._matched_count()
        result["directories"] = self._directory_options()
        return api_mod._cache_put(cache_key, result)

    def get_media_tree(self, options=None):
        import json as _json
        from . import api as api_mod
        from . import library_tree as _tree
        opt = options or {}
        opt_json = _json.dumps(opt, sort_keys=True, ensure_ascii=False)
        cache_key = ("tree", opt_json, api_mod._db_signature())
        cached = api_mod._cache_get(cache_key)
        if cached is not None:
            return cached
        view_fp = (opt_json, api_mod._view_fingerprint())
        disk = api_mod._view_cache_get("tree", view_fp)
        if disk is not None:
            return api_mod._cache_put(cache_key, disk)
        # 封面筛选依赖树 + 封面解析 IO，降级 Python 原路径
        if str(opt.get("match_state") or "").strip().lower() in ("with_cover", "no_cover"):
            return _ORIGINAL.get("get_media_tree")(self, options)
        rows = list(_rust.media_tree_rows(
            _path(), opt, str(db.get_setting("title_lang_pref", "cn") or "cn"),
            _state(), None,
        ))
        directories = self._directory_options()
        tree = _tree.build_tree(rows, str(opt.get("mode") or "series"), directories, self._work_labels())
        groups = self._prune_blacklisted_groups(tree.get("groups") or [])
        if len(groups) != len(tree.get("groups") or []):
            tree = {**tree, "groups": groups}
        result = {
            "ok": True, **tree,
            "total_all": int(db.scalar("SELECT COUNT(*) FROM media_files") or 0),
            "matched": self._matched_count(),
            "directories": directories,
        }
        api_mod._view_cache_put("tree", view_fp, result)
        return api_mod._cache_put(cache_key, result)

    for name, fn in [
        ("get_versions", get_versions),
        ("get_stats", get_stats),
        ("get_history", get_history),
        ("get_watch_stats", get_watch_stats),
        ("get_watch_calendar", get_watch_calendar),
        ("get_work_meta", get_work_meta),
        ("get_episode_review", get_episode_review),
        ("get_watched_list", get_watched_list),
        ("get_directories", get_directories),
        ("scrape_cache_stats", scrape_cache_stats),
        ("get_media_files", get_media_files),
        ("get_completed", get_completed),
        ("get_continue_watching", get_continue_watching),
        ("get_media_files_page", get_media_files_page),
        ("get_media_tree", get_media_tree),
    ]:
        _ORIGINAL[name] = getattr(api_cls, name, None)
        setattr(api_cls, name, fn)
