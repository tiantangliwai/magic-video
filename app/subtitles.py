"""视频同目录外置字幕扫描与匹配。

设计要点（user 需求 2026-11-22）：
- 字幕**不入库**：纯按视频所在目录即时扫描，永远最新，也不污染 media_files /
  剧集墙 / 托盘守护的标题映射。持久化只存「用户手选」到 settings（见 api）。
- 只认 ``config.SUBTITLE_EXTS``，扫描范围 = 视频所在目录 + 常见字幕子目录
  （subs / sub / subtitles / 字幕），不递归整盘。
- 匹配策略：优先「与视频同名」（PotPlayer 默认行为，最可靠）；否则按
  ``scanner.parse_filename`` 提取的 (季, 集) + 归一化标题相似度打分，取最像的。
- 集数不一致时扣大分：调用方会把候选交给用户选，不自动乱配。

本模块只做纯文件 IO + 字符串运算，不碰数据库，便于单测。
"""
from __future__ import annotations

import difflib
import re
import unicodedata
from pathlib import Path

from app import config, scanner

_SUB_DIRS = ("", "subs", "sub", "subtitles", "字幕")
# 字幕文件名里的语言 / 字幕组噪音，归一化标题时剥掉
_LANG_TAGS = re.compile(
    r"\.(sc|tc|scjp|tcjp|jp|zh|zh-cn|zh-hans|zh-hant|chs|cht|简|繁|简繁|简体|繁体|双语|内嵌|外挂)(?=\.|$)",
    re.IGNORECASE,
)
_SEPARATORS = re.compile(r"[\[\]（）()【】{}._\-–—+~:：,，、!！?？'\"]+")


def _norm(text) -> str:
    """轻量归一化：NFKC + 小写 + 去分隔符，用于标题相似度比对。"""
    s = unicodedata.normalize("NFKC", str(text or "")).lower()
    s = _LANG_TAGS.sub(" ", s)
    s = _SEPARATORS.sub(" ", s)
    return re.sub(r"\s+", " ", s).strip()


def scan(video_path: str | Path) -> list[dict]:
    """扫描视频同目录（含字幕子目录）的字幕文件，返回候选列表。

    每项 ``{path, name, ext, season, episode, score}``，按匹配分从高到低排序。
    视频文件不存在 / 目录不可读时返回空列表，不抛异常。
    """
    video = Path(video_path)
    parent = video.parent
    if not parent.is_dir():
        return []
    meta = scanner.parse_filename(video.name)
    v_season = meta.get("season_no")
    v_episode = meta.get("episode_no")
    v_title = _norm(video.stem)

    out: list[dict] = []
    seen: set[str] = set()
    for subdir in _SUB_DIRS:
        folder = parent / subdir if subdir else parent
        if not folder.is_dir():
            continue
        try:
            entries = list(folder.iterdir())
        except OSError:
            continue
        for p in entries:
            if not p.is_file() or p.suffix.lower() not in config.SUBTITLE_EXTS:
                continue
            key = str(p.resolve()).lower()
            if key in seen:
                continue
            seen.add(key)
            sm = scanner.parse_filename(p.name)
            s_season = sm.get("season_no")
            s_episode = sm.get("episode_no")
            s_title = _norm(p.stem)
            score = _score(v_title, v_season, v_episode, s_title, s_season, s_episode,
                           same_name=(p.stem == video.stem))
            out.append({
                "path": str(p), "name": p.name, "ext": p.suffix.lower(),
                "season": s_season, "episode": s_episode, "score": score,
            })
    out.sort(key=lambda x: (-x["score"], x["name"].lower()))
    return out


def find_for_video(video_path: str | Path) -> dict | None:
    """返回最佳匹配的字幕（分数最高者），没有则返回 None。"""
    cands = scan(video_path)
    return cands[0] if cands else None


def best_for_video(video_path: str | Path) -> tuple[str | None, list[dict]]:
    """返回 ``(最佳字幕路径或 None, 候选列表)``，供 API 一次拿全。"""
    cands = scan(video_path)
    return (cands[0]["path"] if cands else None), cands


def _score(v_title, v_season, v_episode, s_title, s_season, s_episode, same_name=False) -> int:
    """匹配打分：同名最高；其次集数一致 + 标题相似。分越高越可信。"""
    if same_name:
        return 1000
    score = 0
    # 集数一致是强信号；一方缺失不加分也不扣分（很多字幕不带集号）
    if v_episode is not None and s_episode is not None:
        score += 300 if int(v_episode) == int(s_episode) else -200
    if v_season is not None and s_season is not None:
        score += 60 if int(v_season) == int(s_season) else -60
    if v_title and s_title:
        ratio = difflib.SequenceMatcher(None, v_title, s_title).ratio()
        score += int(ratio * 100)
        if v_title in s_title or s_title in v_title:
            score += 40
    return score
