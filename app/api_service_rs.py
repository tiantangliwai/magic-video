"""Rust 迁移阶段 6：Api 中 5 个只读方法的可回滚代理（magic-service）。

不修改 api.py 的方法体；通过 ``patch(Api)`` 在运行时把下列方法替换为 Rust 版：
- get_versions / get_stats / get_history / get_watch_stats / get_watch_calendar
- get_work_meta / get_episode_review / get_watched_list / get_directories / scrape_cache_stats
- get_media_files
- get_completed / get_continue_watching（主体 SQL + blacklist 过滤走 Rust，
  树依赖的 _attach_work_titles / _completed_followups 仍走 Python）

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

if os.environ.get("MAGIC_RS_SERVICE") == "1":
    try:
        from . import magic_service as _candidate

        if hasattr(_candidate, "get_stats") and hasattr(_candidate, "get_completed"):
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
    ]:
        setattr(api_cls, name, fn)
