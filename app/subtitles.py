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
import os
import re
import subprocess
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


# ---- 网页版字幕（只读转换，绝不改动用户字幕文件） -----------------------
# 桌面端 PotPlayer 的 select_subtitle 会复制成同名文件，PWA 绝不能这么做：
# 手机端只通过 HTTP 拿到转换后的 WebVTT，磁盘上的字幕保持原样。

def webvtt_cache_dir() -> Path:
    p = config.DATA_DIR / "subtitles_webvtt"
    p.mkdir(parents=True, exist_ok=True)
    return p


def webvtt_cache_file(file_id: int, name: str) -> Path:
    """按 file_id + 字幕文件名做稳定的缓存键；文件名只取 stem 防路径字符。"""
    safe = re.sub(r"[^0-9A-Za-z\u4e00-\u9fff._-]", "_", str(name))[:120]
    digest = __import__("hashlib").sha1(f"{file_id}|{name}".encode("utf-8")).hexdigest()[:12]
    return webvtt_cache_dir() / f"{digest}_{safe}.vtt"


def to_webvtt(src: str | Path, dst: str | Path, *, ffmpeg: str | Path | None = None) -> tuple[bool, str]:
    """把 ASS/SRT 转成 WebVTT 供 iOS Safari <track> 使用。

    - 用 ffmpeg 的 webvtt muxer（本机 Jellyfin 自带即可），保留时间轴与粗体等基础样式；
      复杂 ASS 特效（滚动/卡拉OK）会被简化，这是 WebVTT 格式本身的限制。
    - 原子写：先写 .part 再 replace，避免半截文件被当成缓存命中。
    - 不修改 src；只读。
    返回 ``(ok, error)``。
    """
    source = Path(src)
    target = Path(dst)
    if not source.is_file():
        return False, "字幕文件不存在"
    if source.suffix.lower() not in config.SUBTITLE_EXTS:
        return False, "不支持的字幕格式"
    if ffmpeg is None:
        from .transcoder import ffmpeg_path
        ffmpeg = ffmpeg_path()
    if ffmpeg is None:
        return False, "未找到 ffmpeg（ASS 需要 ffmpeg 转换成 WebVTT）"
    if target.is_file() and target.stat().st_size > 0:
        return True, ""
    tmp = target.with_suffix(".vtt.part")
    cmd = [str(ffmpeg), "-hide_banner", "-loglevel", "error", "-nostdin", "-y",
           "-i", str(source), "-map", "0:s:0?", "-f", "webvtt", str(tmp)]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True,
                              encoding="utf-8", errors="replace", timeout=120,
                              creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except (OSError, subprocess.SubprocessError) as exc:
        return False, f"转换失败：{exc}"
    if proc.returncode != 0 or not tmp.is_file() or tmp.stat().st_size == 0:
        detail = (proc.stderr or "").strip().splitlines()[-1][:200] if proc.stderr else "无输出"
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        return False, f"字幕转换失败：{detail}"
    try:
        os.replace(tmp, target)
    except OSError as exc:
        return False, f"写入缓存失败：{exc}"
    return True, ""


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
