"""pywebview 的 js_api：前端与本地数据之间的唯一桥梁。"""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import urllib.parse
import webbrowser
from collections import Counter
from datetime import datetime, timedelta
from pathlib import Path

import psutil

from . import (
    __version__, autostart, backup, blacklist, bluetooth, config, covers, db, embedded_player,
    everything, file_ops, importer, library_tree, listimport, metadata, obsidian,
    panels, potplayer, runtime, scanner, snapshot, subtitles, textmatch, theme_native,
    watchlist, websearch,
)


# 单次人工删除的文件数上限：一部剧通常十几到几十集，给足余量又防误传整库
_MAX_DELETE_FILES = 300

# 用户手工修改的作品名：存在 settings 里的一份 JSON 映射（分组 id -> 名称）。
# 只影响展示标签，不改 media_files 的任何字段；不引入新表、不需要迁移。
_WORK_LABELS_KEY = "work_labels_json"

# 打包版可执行文件名（小写）。守护进程识别要跨形态生效：源码版主窗口跑的是
# python.exe，看不到 --daemon 的 exe 守护，会误报「未启动」。
_PRODUCT_EXE_NAME = "magic video.exe"

# 「打开看过的列表」自动补同步的节流：切页 / 改标题都会重渲染列表，
# 每次都全扫一遍已完成的播放记录没必要，8 秒内只跑一次。
_AUTO_SYNC_INTERVAL = 8.0
_AUTO_SYNC_AT = 0.0

# 剧集墙「查看分集」的搜索词清洗：树分组偶尔把 [1.36G] 这类文件大小当成
# 作品名，此时退回文件名方括号里的真实中文片名（例：[爱的躯壳].La.Belle...）。
_CARD_CJK_RE = re.compile(r"[\u4e00-\u9fff]{2,}")
_CARD_BRACKET_RE = re.compile(r"[\[【《（(]([^\[\]【】》（）()]{2,24})[\]】》）)]")
_CARD_NOISE_WORDS = (
    "字幕", "中字", "双语", "国配", "粤配", "无修", "高清", "合集",
    "下载", "预览", "未删减", "完整版", "先行", "特典",
)

# 纯英文作品「查看分集」兜底词的噪音过滤：发布组名、语言/字幕标记、压制参数。
# 发布目录名常混进这些词（XKSub / CHS JAP / 1080p），拿整串 label 去 LIKE 一个都命中不了。
_LATIN_SEARCH_NOISE = frozenset({
    "xksub", "xk", "sub", "subs", "chs", "cht", "ch", "jap", "jpn", "jp",
    "eng", "gb", "big5", "tv", "rip", "web", "bd", "cd1", "cd2", "waf",
    "1080p", "720p", "2160p", "480p", "360p", "10bit", "8bit", "hevc", "avc",
    "bdrip", "webrip", "webdl", "bluray", "hdrip", "dvdrip", "hdtv",
    "flac", "aac", "aac2", "ac3", "eac3", "dts", "opus", "mp3", "mp4", "mkv", "avi",
    "x264", "x265", "h264", "h265", "season", "episode", "movie", "part",
})
_LATIN_TOKEN_RE = re.compile(r"[A-Za-z][A-Za-z0-9]{2,}")

# 封面 data URI 缓存：key 是缓存文件名，值为 (mtime_ns, size, data_uri)。
# 切视图时同一批封面不必重复读盘 + base64 编码，这是「切到媒体库卡顿」的主因之一；
# 文件被人工封面覆盖后 mtime 变化会自动失效，不需要手动清。
_COVER_URI_CACHE: dict[str, tuple[int, int, str]] = {}

# 媒体库 / 剧集墙的整份结果缓存。这两个接口每次都要扫全表 + 分组 + 解析封面，
# 实测 2100 个文件要 1.1 秒；来回切视图时完全没必要重算。
# 失效靠「数据库文件签名」而不是时间：任何写库（扫描 / 改名 / 改设置）都会让
# WAL 的 mtime/size 变化，签名一变缓存自动作废，所以看到的数据永远不是旧的。
_MEDIA_CACHE_TTL = 20.0
_MEDIA_CACHE: dict[tuple, tuple[float, dict]] = {}

# 跨进程磁盘缓存：进程内 _MEDIA_CACHE 一重启就空，导致「首次点开剧集墙/媒体库很慢」。
# 指纹必须覆盖所有会改变卡片/树输出的因素（见 _view_fingerprint），缺一项就会在
# 封面设定 / 黑名单 / 改名后继续展示旧数据。缓存文件放在数据目录，绝不写安装目录。
_VIEW_CACHE_DIR = "view-cache"
_VIEW_CACHE_VERSION = 1
_VIEW_CACHE_MAX = 12          # 每个视图最多留几份指纹快照，防止长期运行堆积


def _view_fingerprint() -> tuple:
    """影响「墙 / 树」输出的全部数据指纹，跨进程稳定（不含 write_count / mtime）。"""
    media = _data_fingerprint()  # 行数、最大 id、名称总长、软删、看过列表统计
    # 用户手改的作品名：只改 settings 里的 JSON，不改 media_files，必须单独算进去
    labels = db.get_setting(_WORK_LABELS_KEY, "") or ""
    # 黑名单词表 / 开关 / 路径：变化会改变过滤结果
    ban = (str(db.get_setting("blacklist_enabled", "") or ""),
           str(db.get_setting("video_blacklist", "") or ""),
           str(db.get_setting("video_blacklist_paths", "") or ""))
    # 展示标题偏好：COLLATE / display_title 表达式随之变化
    pref = str(db.get_setting("title_lang_pref", "") or "")
    # 封面：本机缓存目录的文件名集合 + subjects 里的封面记录条数。
    # 设定/清除单张封面只动这两处，必须让墙缓存失效，否则「设了封面不显示」。
    try:
        cover_names = tuple(sorted(p.name for p in config.COVER_DIR.glob("*.jpg"))) \
            if config.COVER_DIR.is_dir() else ()
    except OSError:
        cover_names = ()
    try:
        cover_rows = db.scalar("SELECT COUNT(*) FROM subjects WHERE cover_local IS NOT NULL "
                               "AND cover_local <> ''") or 0
    except Exception:
        cover_rows = 0
    # 「清除封面」的墓碑：只改 settings 里的 JSON，不删文件；不清算进去会复活封面
    cleared = str(db.get_setting(covers._CLEARED_KEY, "") or "")
    return (media, str(labels), ban, pref, cover_names, cover_rows, cleared)


def _view_cache_path(view: str, fingerprint: tuple) -> Path:
    raw = json.dumps([_VIEW_CACHE_VERSION, __version__, view, fingerprint],
                     sort_keys=True, ensure_ascii=False, default=str)
    digest = hashlib.sha1(raw.encode("utf-8")).hexdigest()
    return Path(config.DATA_DIR) / _VIEW_CACHE_DIR / f"{view}-{digest}.json"


def _view_cache_get(view: str, fingerprint: tuple) -> dict | None:
    path = _view_cache_path(view, fingerprint)
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
        return payload if isinstance(payload, dict) else None
    except (OSError, ValueError, TypeError):
        return None


def _view_cache_put(view: str, fingerprint: tuple, value: dict) -> None:
    try:
        folder = Path(config.DATA_DIR) / _VIEW_CACHE_DIR
        folder.mkdir(parents=True, exist_ok=True)
        path = _view_cache_path(view, fingerprint)
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")
        os.replace(tmp, path)
        kept = sorted(folder.glob(f"{view}-*.json"), key=lambda p: p.stat().st_mtime)
        for stale in kept[:-_VIEW_CACHE_MAX]:
            try:
                stale.unlink()
            except OSError:
                pass
    except (OSError, ValueError, TypeError):
        pass   # 缓存写失败绝不影响功能，下次重新算即可


def _session_ms_and_estimate(row: dict) -> tuple[int, bool]:
    """取会话时长；watched_ms 缺失的旧会话用播放区间做保守估算。

    ``watch_sessions.watched_ms`` 是 v0.1.6 才加的列，迁移只 ADD COLUMN DEFAULT 0，
    此前所有会话都是 0。统计只认它会把「看了一整天」显示成 0。这里在**读取时**
    估算，不写库、不改 schema，也不把估算混进 watched_ms 的精确口径：
    - 只有 ``watched_ms == 0`` 且区间 >= 1 分钟才估（短会话视为合法的 0）；
    - 拖进度条把 max_ms 抬高、最后停在靠前位置时，保守只算到 to_ms；
    - 单条上限 12 小时，避免异常数据把统计拉爆。
    """
    exact = int(row.get("watched_ms") or 0)
    if exact > 0:
        return exact, False
    frm = max(0, int(row.get("from_ms") or 0))
    to = max(0, int(row.get("to_ms") or 0))
    mx = max(0, int(row.get("max_ms") or 0))
    span = mx - frm
    if span < 60_000:
        return 0, False
    # 拖动异常：最远位置远高于最后位置，说明跳着看过，只保守算到最后停下的位置
    if to >= frm and (mx - to) > span * 0.5:
        span = to - frm
    return min(max(0, span), 12 * 3600 * 1000), True


def _display_title_expr() -> str:
    """列表展示用标题表达式，按 ``title_lang_pref`` 决定中文名与原名谁优先。

    ``cn``（默认）：优先中文名，没有则用原名；``orig``：优先原名（日文/英文），
    没有则回退中文名。用户手改的 ``custom_title`` 始终最高优先——它和搜索、
    展示同源，改名后平铺列表 / 历史 / 搜索结果都显示同一个新名字。
    """
    pref = str(db.get_setting("title_lang_pref", "cn") or "cn").lower()
    if pref in ("orig", "original", "en", "jp", "ja"):
        return "COALESCE(f.custom_title, f.title_guess, f.title_cn)"
    return "COALESCE(f.custom_title, f.title_cn, f.title_guess)"

# 多版本（P2-3）：同一 (作品, 季, 集) 存在多份文件时，平铺列表给一个版本下拉。
# 索引按数据指纹缓存，不在每次翻页时重扫全表。
def _version_index() -> dict:
    key = ("versions", _db_signature())
    cached = _cache_get(key)
    if cached is not None:
        return cached
    rows = db.rows(
        "SELECT COALESCE(NULLIF(TRIM(COALESCE(title_cn, title_guess)), ''), filename) AS t, "
        "COALESCE(season_no, 0) AS s, episode_no AS e, id, filename "
        "FROM media_files WHERE COALESCE(deleted_at, '') = '' AND episode_no IS NOT NULL "
        "ORDER BY COALESCE(size, 0) DESC, id"
    )
    index: dict[tuple, list[dict]] = {}
    for row in rows:
        index.setdefault((row["t"], int(row["s"]), int(row["e"])), []).append(
            {"file_id": row["id"], "filename": row["filename"]})
    # 只有真的多份才附加，单版本行多带一个字段只会让前端多判断
    return _cache_put(key, {k: v for k, v in index.items() if len(v) > 1})


def _attach_versions(rows: list[dict]) -> None:
    """给平铺列表的行补 ``versions``（仅当同一集有多份文件时）。"""
    if not rows:
        return
    index = _version_index()
    if not index:
        return
    for row in rows:
        episode = row.get("episode_no")
        if episode is None:
            continue
        title = str(row.get("title_cn") or row.get("title_guess")
                    or row.get("filename") or "").strip()
        if not title:
            continue
        versions = index.get((title, int(row.get("season_no") or 0), int(episode)))
        if versions and len(versions) > 1:
            row["versions"] = versions


# 文件浏览的排序白名单：用户输入只能选键，绝不直接拼进 SQL
_MEDIA_SORTS = {
    "newest": "f.id DESC",
    "name": "f.filename COLLATE NOCASE ASC",
    "cn": "COALESCE(f.title_cn, f.title_guess, f.filename) COLLATE NOCASE ASC",
    "size": "COALESCE(f.size, 0) DESC, f.id DESC",
    "progress": "COALESCE(p.percent, 0) DESC, f.id DESC",
}


def _data_fingerprint() -> tuple:
    """与「写库次数」无关的纯数据指纹：媒体行统计 + 看过的列表行统计。

    播放进度写入（守护每 3 秒一次）不会改变它，所以基于它的缓存不会被正常
    播放打断；导入 / 同步看过的列表、改名、增删文件则一定会变。
    """
    values = (0, 0, 0, 0, 0)
    try:
        row = db.row(
            "SELECT COUNT(*) AS n, COALESCE(MAX(id), 0) AS max_id, "
            "COALESCE(SUM(LENGTH(filename)), 0) AS fn, "
            "COALESCE(SUM(LENGTH(COALESCE(title_cn, ''))), 0) AS cn, "
            "COALESCE(SUM(CASE WHEN COALESCE(deleted_at, '') <> '' THEN 1 ELSE 0 END), 0) AS del "
            "FROM media_files"
        ) or {}
        values = tuple(int(row.get(k) or 0) for k in ("n", "max_id", "fn", "cn", "del"))
    except Exception:
        pass
    watched = (0, 0)
    try:
        row = db.row(
            "SELECT COUNT(*) AS n, COALESCE(SUM(LENGTH(COALESCE(title, '')) "
            "+ LENGTH(COALESCE(title_cn, ''))), 0) AS wl FROM watched_list"
        ) or {}
        watched = (int(row.get("n") or 0), int(row.get("wl") or 0))
    except Exception:
        pass
    return values + watched


def _db_signature() -> tuple:
    """媒体数据的指纹，用来判断缓存是否还有效。

    刻意**不用**数据库文件 mtime：守护进程每 3 秒写一次播放进度，mtime 一直在变，
    缓存会永远失效。这里只统计「影响分组的字段」：行数、最大 id、
    文件名 / 中文名的总长度、软删除行数、看过的列表行数与标题长度，
    再叠加本进程的写库次数（覆盖改设置这类不改变上述统计的写）。
    播放进度的具体位置不影响分组与标记，故意不纳入。

    「看过的列表」单独算一份：剧集墙卡片的「看过」标记跟着它走，
    同步 / 导入 / 清空之后必须失效，否则标记会停在旧状态。
    """
    # 键里带库路径：测试会在临时库之间来回切，只看计数会把上一个库的结果带过来
    return (str(config.DB_PATH), db.write_count()) + _data_fingerprint()


def _covered_ids_from_rows(rows: list[dict], labels: dict | None = None,
                           directories: list[dict] | None = None) -> set[int]:
    """判断这批文件行里哪些「有封面」，返回有封面的 file id 集合。

    封面是作品级的，是否有图必须走 :func:`covers.resolve_cover_many`（本机缓存 +
    subjects + 随包资产 + 模糊兜底），跟剧集墙卡片看到的是同一套逻辑——这样
    「有封面」筛出来的作品，卡片上一定真能看到图。SQL 表达不了这套判断，故在
    Python 侧解析后把 id 集合回填成 ``f.id IN(...)`` 条件。

    关键：封面是用户照着**剧集墙卡片标题**（即 series 分组 label）设的，分组
    label 在无中文名时来自文件夹名、改名后来自 work_labels，未必出现在任何
    文件行的 title_cn / title_guess / filename 里。所以除了文件行自身的标题，
    还要构建一次 series 树，把每个分组的 label 与季卡片标题注入成组内文件的
    候选标题（与 get_poster_wall 的 pending 候选同源），否则「无中文名但按
    文件夹名设过封面」的作品会被误判成没封面（用户 2026-11-19 反馈）。
    """
    if not rows:
        return set()
    file_cands: dict[int, list[str]] = {}
    all_titles: set[str] = set()

    def add(fid: int, value: str) -> None:
        value = str(value or "").strip()
        if not value:
            return
        cands = file_cands.setdefault(fid, [])
        if value not in cands:
            cands.append(value)
            all_titles.add(value)

    for r in rows:
        try:
            fid = int(r["id"])
        except (TypeError, ValueError, KeyError):
            continue
        for key in ("display_title", "title_cn", "title_guess", "title_raw", "filename"):
            add(fid, r.get(key))

    # 补上「分组 label」这一族候选：与剧集墙卡片设封面时用的 key 对齐。
    # build_tree 需要 path / season_no / episode_no 等字段；缺失时退化为按标题
    # 分组，仍不影响已有候选，只是拿不到文件夹名 label——那种情况本就没有可注入
    # 的分组名，保持原有判断即可。
    try:
        tree = library_tree.build_tree(rows, "series", directories, labels)
    except (KeyError, TypeError, ValueError):
        tree = {"groups": []}
    for group in tree.get("groups") or []:
        glabel = str(group.get("label") or "").strip()
        group_titles = [glabel]
        # 季卡片标题「作品 · 第 N 季」也是设封面时可用的 key（按季单独设图）
        for child in group.get("children") or []:
            season_label = str(child.get("label") or "").strip()
            if glabel and season_label:
                group_titles.append(f"{glabel} · {season_label}")
        member_ids = _series_member_ids_from_group(group)
        for fid in member_ids:
            for title in group_titles:
                add(fid, title)

    if not all_titles:
        return set()
    resolved = covers.resolve_cover_many([(title, [title]) for title in all_titles])
    covered_titles = {title for title, name in resolved.items() if name}
    return {fid for fid, cands in file_cands.items()
            if any(c in covered_titles for c in cands)}


def _series_member_ids_from_group(group: dict) -> list[int]:
    """从一个已构建的 series group 收集组内全部 file id（含合并掉的多版本）。

    与 Api._series_member_ids 的区别：那个按 gid 反查全库，这里直接从传入的
    分组节点取，供封面筛选在「已按其它条件筛过的候选行」上就地分组使用。
    """
    ids: list[int] = []
    seen: set[int] = set()

    def walk(node: dict) -> None:
        for item in node.get("files") or []:
            fid = item.get("id")
            if fid is not None:
                fid = int(fid)
                if fid not in seen:
                    seen.add(fid)
                    ids.append(fid)
            for ver in item.get("versions") or []:
                vid = ver.get("file_id")
                if vid is not None:
                    vid = int(vid)
                    if vid not in seen:
                        seen.add(vid)
                        ids.append(vid)
        for child in node.get("children") or []:
            walk(child)

    walk(group)
    return ids


def _work_titles_from_tree(tree: dict) -> dict[int, str]:
    """从 series 树提取 ``file_id -> 作品名``（分组 label）。

    总览 / 继续观看的进度项要同时显示「作品名 + 单集名」。作品名必须和剧集墙
    卡片标题同源——用户改过文件夹名、手改过作品名（work_labels）、或导入了中文名，
    都要认同一份。所以直接复用 series 树的分组 label，不另写一套推导逻辑。
    季节点下的文件也归到作品 label（不显示「作品 · 第 N 季」，避免进度项太长）。
    """
    mapping: dict[int, str] = {}
    for group in tree.get("groups") or []:
        label = str(group.get("label") or "").strip()
        if not label:
            continue
        nodes = [group, *(group.get("children") or [])]
        for node in nodes:
            for item in node.get("files") or []:
                fid = item.get("id")
                if fid is not None:
                    mapping.setdefault(int(fid), label)
    return mapping


def _cache_get(key: tuple):
    item = _MEDIA_CACHE.get(key)
    if item and (time.monotonic() - item[0]) < _MEDIA_CACHE_TTL:
        return item[1]
    return None


def _cache_put(key: tuple, value: dict) -> dict:
    # 只留最近若干条，避免长时间运行后无限增长（键里带选项，理论上可枚举）
    if len(_MEDIA_CACHE) > 24:
        _MEDIA_CACHE.clear()
    _MEDIA_CACHE[key] = (time.monotonic(), value)
    return value


# ---- 剧集墙「是否看过」标记 -------------------------------------------------
# 两个数据源合起来才完整：
#   1) watch_progress：本软件里真正播过的集（精确到集，能算 3/12）；
#   2) watched_list：导入 / 同步来的「看过的列表」（作品级，本地没有播放记录
#      也应当算看过，否则用户导了几百部之后剧集墙全是「未看」，标记就没意义）。
# 匹配沿用 watchlist 现成的规则（首个命中即停、短英文词只认独立单词），
# 不另写一套模糊匹配，避免误标。

def _group_file_ids(node: dict) -> list[int]:
    """递归收集分组（含季子节点）里的全部文件 id，用来和看过的列表求交集。"""
    ids: list[int] = []
    stack = [node]
    while stack:
        current = stack.pop()
        for item in current.get("files") or []:
            fid = item.get("id")
            if fid is not None:
                ids.append(int(fid))
        stack.extend(current.get("children") or [])
    return ids


_WATCHED_CACHE: dict = {"key": None, "items": []}


def _title_contains(card_names: list[str], wanted: str) -> bool:
    """卡片名与看过的列表标题是否确实是同一部作品。

    ``watchlist.match_files`` 是给追剧列表用的**宽松**匹配（首个命中即停，
    还会退化到「作品名里最具体的一段」），直接用会把
    「斯巴达300勇士」算到「斯巴达克斯第二季」头上、「After Story」算到
    「内情 The inside story」头上、`real真实` 算到一部英文片头上。
    标记是二元判断，错标比漏标更伤信任，所以这里只认：

    * 归一化后完全相等；或
    * 一方完整包含另一方，且**短的那一侧至少 4 个字符**。

    2~3 字的通用前缀（「魔王」「斯巴达」）永远不认，那些交给完全相等。
    """
    target = textmatch.normalize(wanted)
    if len(target) < 2:
        return False
    for name in card_names:
        current = textmatch.normalize(name)
        if len(current) < 2:
            continue
        if current == target:
            return True
        short, long = (current, target) if len(current) <= len(target) else (target, current)
        if len(short) >= 4 and short in long:
            return True
    return False


def _watched_list_matches() -> list[tuple[frozenset[int], str]]:
    """「看过的列表」里每条记录 -> (它匹配到的本地文件 id, 原始标题)。

    建索引 + 匹配一次约 200ms，所以按数据指纹缓存。这里**刻意不含写库次数**：
    守护每 3 秒写一次播放进度，写计数一直在涨，带上它等于每 3 秒重算一遍。
    指纹里的「看过的列表行数 + 标题长度」已经能覆盖导入 / 同步 / 清空。
    """
    key = (str(config.DB_PATH),) + _data_fingerprint()
    if _WATCHED_CACHE["key"] == key:
        return _WATCHED_CACHE["items"]
    items: list[tuple[frozenset[int], str]] = []
    rows = db.rows("SELECT title, title_cn FROM watched_list")
    if rows:
        media = watchlist.media_index()      # 整批只建一次索引，不是每行一次
        for row in rows:
            for candidate in (row.get("title_cn"), row.get("title")):
                name = str(candidate or "").strip()
                if not name:
                    continue
                count, hits, _keyword = watchlist.match_files(name, media)
                if count:
                    ids = frozenset(int(h["id"]) for h in hits if h.get("id") is not None)
                    items.append((ids, name))
                    break
    _WATCHED_CACHE.update(key=key, items=items)
    return items


def _watch_state(all_done: bool, watched: int, playing: int, listed: bool) -> str:
    """卡片状态，前端只按这个字符串渲染，不在 JS 里重算优先级。

    优先级：整部看完 > 看过一部分 > 看了一半 > 在「看过的列表」里 > 未看。
    ``watching`` 排在 ``listed`` 前面：有真实进度时以进度为准。
    """
    if all_done:
        return "done"
    if watched:
        return "partial"
    if playing:
        return "watching"
    if listed:
        return "listed"
    return "none"


class Api:
    def __init__(self):
        # 必须是私有属性：pywebview 会 dir() 深度反射 js_api，公开持有 Window
        # 会把 .NET WinForms 控件树整个遍历一遍（CoreWebView2 getter 即在此抛
        # E_NOINTERFACE 并刷屏报错），同时严重拖慢启动。下划线开头会被跳过。
        self._window = None
        self._last_scan: dict | None = None
        # 仅记录「本进程已成功拉起过守护」，避免窗口就绪 + 前端 init 重复调用时
        # 在进程刚 spawn、psutil 还看不到的极短窗口里拉起第二个托盘图标。
        # 绝不在这里直接启动守护：Api() 会被单元测试大量实例化。
        self._daemon_auto_started = False
        db.init_db()
        metadata.ensure_builtin_loaded()

    def attach_window(self, window) -> None:
        self._window = window

    def get_app_info(self) -> dict:
        return {
            "version": __version__,
            "app_dir": str(config.APP_DIR),
            "db_path": str(config.DB_PATH),
            "potplayer": potplayer.potplayer_exe(),
            "python": sys.version.split()[0],
            "theme": self._theme(),
            # 每行卡片数：随主题一起在首屏注入，避免刷新后短暂按默认列数排布
            "poster_columns": self._poster_columns(),
        }

    @staticmethod
    def _poster_columns() -> int:
        """海报墙列数：0=自动，2~10=固定；越界值回退默认，避免破坏网格布局。"""
        try:
            n = int(str(db.get_setting("poster_columns", 0)).strip())
        except (TypeError, ValueError):
            return 0
        return n if n == 0 or 2 <= n <= 10 else 0

    @staticmethod
    def _theme() -> str:
        value = str(db.get_setting("theme", config.DEFAULTS["theme"])).strip().lower()
        return value if value in ("light", "dark") else "light"

    # ---- 独立工具窗口（设置 / 扫描 / 导入）-----------------------------------
    def open_panel(self, name: str) -> dict:
        """打开/聚焦一个独立工具窗口。

        面板是独立原生窗口（能拖出主窗口边界、与主窗口并行操作），不是 HTML 覆盖层。
        主题走持久化的软件主题，保证首帧正确。
        """
        return panels.open_panel(str(name or "").strip(), self._theme())

    def close_panel(self, name: str) -> dict:
        """隐藏一个独立工具窗口（不销毁，重复打开保留状态）。"""
        return panels.close_panel(str(name or "").strip())

    def list_panels(self) -> dict:
        """已打开的面板列表，供前端恢复/诊断（只读）。"""
        return {"ok": True, "open": sorted(p for p in panels.PANEL_TITLES if panels.is_open(p))}

    def set_theme(self, theme: str) -> dict:
        """切换黑/白展示风格；只接受两个值，避免非法输入。"""
        wanted = str(theme or "").strip().lower()
        if wanted not in ("light", "dark"):
            return {"ok": False, "error": "主题只支持 light / dark"}
        db.set_setting("theme", wanted)
        # 网页顶栏由 CSS 变量控制，原生标题栏得靠 DWM；失败也不影响主题切换
        try:
            theme_native.apply(wanted)
        except Exception:
            pass
        return {"ok": True, "theme": wanted}

    def sync_native_theme(self) -> dict:
        """窗口就绪后同步一次原生标题栏（重启后深色不会又变成一条白）。"""
        try:
            return theme_native.apply(self._theme())
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def get_stats(self) -> dict:
        ban_sql, ban_params = blacklist.sql_clause("f")
        files_where = f" WHERE {ban_sql}" if ban_sql else ""
        prog_where = f" AND {ban_sql}" if ban_sql else ""
        return db.row(
            "SELECT "
            f"(SELECT COUNT(*) FROM media_files f{files_where}) AS files, "
            "(SELECT COUNT(*) FROM watched_list) AS watched, "
            "(SELECT COUNT(*) FROM watch_sessions) AS sessions, "
            "(SELECT COUNT(*) FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
            f"WHERE p.completed = 0 AND p.position_ms > 0{prog_where}) AS in_progress, "
            "(SELECT COUNT(*) FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
            f"WHERE p.completed = 1{prog_where}) AS completed",
            tuple(ban_params) * 3,
        ) or {}

    def get_player_status(self) -> dict:
        status = potplayer.read_status()
        if status.get("available") and status.get("media_name"):
            hit = potplayer.resolve_media(status["media_name"])
            status["file_id"] = hit["id"] if hit else None
            status["title_cn"] = (
                (hit or {}).get("title_cn")
                or (hit or {}).get("title_guess")
                or status["media_name"]
            )
        return status

    def _attach_work_titles(self, rows: list[dict]) -> list[dict]:
        """给进度项补 ``work_title``（作品名），与剧集墙卡片标题同源。

        只补缺失的字段，不改单条 ``display_title``（单集名）——前端两行分别展示，
        这样「改过作品名但文件名推导出的单集名还是旧的」时也能一眼对上是哪部剧。
        建树本身走 ``get_media_tree`` 的指纹缓存，正常播放进度写入不会触发重算。
        """
        if not rows:
            return rows
        try:
            tree = self.get_media_tree({"mode": "series"})
            mapping = _work_titles_from_tree(tree)
        except Exception:
            return rows
        for row in rows:
            if row.get("work_title"):
                continue
            fid = row.get("file_id")
            label = mapping.get(int(fid)) if fid is not None else None
            if label:
                row["work_title"] = label
        return rows

    def get_continue_watching(self, limit: int = 50) -> list[dict]:
        size = max(1, int(limit or 50))
        rows = db.rows(
            "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, "
            f"{_display_title_expr()} AS display_title, "
            "f.season_no, f.episode_no "
            "FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
            "WHERE p.completed = 0 AND p.position_ms > 0 AND p.dismissed_at IS NULL "
            "ORDER BY p.last_played_at DESC LIMIT ?",
            (size,),
        )
        rows = blacklist.filter_rows(rows, keys=("display_title", "filename", "title_guess"))
        seen = {str(r.get("display_title") or r.get("filename") or "").strip() for r in rows}
        rows.extend(self._completed_followups(size, seen))
        rows.sort(key=lambda r: str(r.get("last_played_at") or ""), reverse=True)
        return self._attach_work_titles(rows[:size])

    def get_completed(self, limit: int = 50) -> list[dict]:
        """已看完的条目，供「继续观看」页做纠错（标记未看 / 重看）。"""
        rows = db.rows(
            "SELECT p.*, f.filename, f.path, f.title_guess, f.deleted_at, "
            f"{_display_title_expr()} AS display_title, "
            "f.season_no, f.episode_no "
            "FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
            "WHERE p.completed = 1 ORDER BY p.last_played_at DESC LIMIT ?",
            (int(limit),),
        )
        rows = blacklist.filter_rows(rows, keys=("display_title", "filename", "title_guess"))
        return self._attach_work_titles(rows)

    def _completed_followups(self, limit: int, seen: set[str] | None = None) -> list[dict]:
        """已看完但有下一集：以「下一集」形态补进继续观看。

        完成判定与 watch_progress 的 completed/position_ms 一律不动（历史是不可变事实日志，
        完成率也依赖 completed）。这里只在取数侧补一条指向下一集的卡片，让
        「看完第 1 集 → 继续观看里直接点第 2 集」闭环。边界：
        - 全剧看完（player_adjacent 报最后一集）自然消失；跨季沿用既有整部作品排序；
        - 下一集已移入回收站、完成项被 dismiss、命中黑名单 → 不补；
        - 每部作品只按**最新一条**完成记录决策一次，失败不回退到更早的集。
        """
        try:
            size = max(1, min(int(limit or 50), 60))
        except (TypeError, ValueError):
            size = 50
        rows = blacklist.filter_rows(
            db.rows(
                "SELECT p.file_id, p.last_played_at, f.title_guess, f.filename, "
                f"{_display_title_expr()} AS display_title, "
                "f.season_no, f.episode_no "
                "FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
                "WHERE p.completed = 1 AND p.dismissed_at IS NULL "
                "AND COALESCE(f.deleted_at, '') = '' "
                "ORDER BY p.last_played_at DESC LIMIT ?",
                (max(size * 2, 20),),
            ),
            keys=("display_title", "filename", "title_guess"),
        )
        if not rows:
            return []
        tree = self.get_media_tree({"mode": "series"})
        locked = set(seen or ())
        pairs: list[tuple[dict, dict, str, int | None, int]] = []
        for src in rows:
            title = str(src.get("display_title") or src.get("filename") or "").strip()
            if not title or title in locked:
                continue
            locked.add(title)
            hit = self._adjacent_in_tree(tree, int(src["file_id"]), "next")
            if not hit.get("ok"):
                continue
            ep = hit.get("episode")
            if ep is None or int(ep) <= 0:
                # 下一集是无集号的 PV / NCOP / 剧场版：不是可追看的「下一集」。
                # 否则界面会显示成「接第 12 集 → 第 0 集」。
                continue
            target = db.row(
                "SELECT f.id, f.filename, f.path, f.title_guess, f.season_no, f.episode_no, "
                "f.deleted_at, COALESCE(p.completed, 0) AS completed "
                "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
                "WHERE f.id = ?", (hit["file_id"],),
            )
            if not target or target["deleted_at"]:
                continue
            if int(target["completed"] or 0) == 1:
                # 下一集本身已看完（移除更新的完成项后会回退到更早的完成集）：
                # 不能再提示「播放下一集」。
                continue
            pairs.append((src, target, title, hit.get("from_episode"), ep))
        if not pairs:
            return []
        entries = [
            {
                "file_id": target["id"], "filename": target["filename"],
                "path": target["path"], "title_guess": target["title_guess"],
                "deleted_at": None, "display_title": title,
                "season_no": target["season_no"], "episode_no": episode,
                "position_ms": 0, "duration_ms": 0, "percent": 0, "completed": 0,
                "last_played_at": src["last_played_at"],
                # from_file_id 才是催生这条伪条目的「已完成的那一集」；移除时必须
                # 软删它（它有 watch_progress 行），而不是下一集（多半还没播过）。
                "after_completed": True, "from_file_id": int(src["file_id"]),
                "from_episode": src_ep if src_ep is not None else src["episode_no"],
            }
            for src, target, title, src_ep, episode in pairs
        ]
        entries = blacklist.filter_rows(entries, keys=("display_title", "filename", "title_guess"))
        return entries[:size]

    def dismiss_continue_watching(self, file_id: int, restore: bool = False) -> dict:
        """「继续观看」人工移除 / 恢复：**软删除，只 UPDATE 标记**。

        进度、断点、观看会话、本地文件一律不动；再次播放该文件时
        ``_play_target`` 会自动清标记，让它重新回到继续观看列表。
        """
        try:
            fid = int(file_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "无效的文件 ID"}
        if not db.scalar("SELECT 1 FROM watch_progress WHERE file_id = ?", (fid,)):
            return {"ok": False, "error": "找不到该条播放进度"}
        stamp = None if restore in (True, 1, "1", "true", "on") else db.now()
        db.execute(
            "UPDATE watch_progress SET dismissed_at = ?, updated_at = ? WHERE file_id = ?",
            (stamp, db.now(), fid),
        )
        return {"ok": True, "file_id": fid, "dismissed": stamp is not None,
                "kept_progress": True, "kept_sessions": True}

    def _ensure_progress(self, file_id: int) -> None:
        stamp = db.now()
        db.execute(
            "INSERT OR IGNORE INTO watch_progress"
            "(file_id, position_ms, duration_ms, percent, completed, "
            "first_played_at, last_played_at, updated_at) VALUES (?, 0, 0, 0, 0, ?, ?, ?)",
            (file_id, stamp, stamp, stamp),
        )

    def _set_watch_state(self, file_id: int, completed: int, *,
                         sync_watched: bool = True) -> dict:
        """标记已看/未看；两种操作都清空续播点，但绝不删除 watch_sessions 历史。

        ``sync_watched``：手动标「已看」时顺手把作品同步进看过的列表（与自动同步
        同一套逻辑）；批量标记时为 False，由调用方在循环结束后统一同步一次。
        """
        try:
            fid = int(file_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "无效的文件 ID"}
        if not db.scalar("SELECT 1 FROM media_files WHERE id = ?", (fid,)):
            return {"ok": False, "error": "找不到该文件记录"}
        self._ensure_progress(fid)
        db.execute(
            "UPDATE watch_progress SET completed = ?, position_ms = 0, percent = 0, "
            "last_played_at = COALESCE(last_played_at, ?), updated_at = ? WHERE file_id = ?",
            (completed, db.now(), db.now(), fid),
        )
        if completed and sync_watched:
            self._sync_watched_for_file(fid)
        return {"ok": True, "file_id": fid, "completed": completed}

    def _sync_watched_for_file(self, file_id: int) -> None:
        """把该文件所属作品补进看过的列表；失败静默（不改动返回值）。"""
        try:
            if not db.get_int("auto_sync_watched", 1):
                return
            row = db.row(
                "SELECT title_cn, title_guess, title_raw, filename, episode_no "
                "FROM media_files WHERE id = ?", (int(file_id),))
            if not row:
                return
            title = (row.get("title_cn") or row.get("title_guess")
                     or row.get("title_raw") or row.get("filename") or "")
            title = importer.work_title_from_filename(title, row.get("episode_no"))
            if title:
                importer.sync_watched_from_progress(
                    only_titles=[title], merge_duplicates=False)
        except Exception:
            pass

    def mark_watched(self, file_id: int) -> dict:
        return self._set_watch_state(file_id, 1)

    def mark_unwatched(self, file_id: int) -> dict:
        """Kodi 语义：标记未看会同时清除 resume point，历史条目保留。"""
        return self._set_watch_state(file_id, 0)

    def reset_progress(self, file_id: int) -> dict:
        """一键重置进度（等价于「标记未看」），用于纠错与重新观看。"""
        return self._set_watch_state(file_id, 0)

    def batch_mark(self, file_ids: list, action: str = "watched") -> dict:
        """批量标记已看 / 未看 / 重置进度（v0.1.6）。

        复用单条 ``_set_watch_state``，语义完全一致：只改 ``watch_progress``，
        绝不删 ``watch_sessions`` 历史。逐条容错，单条失败不影响其余。
        """
        mapping = {
            "watched": 1, "mark_watched": 1, "done": 1,
            "unwatched": 0, "mark_unwatched": 0, "reset": 0, "reset_progress": 0,
        }
        key = str(action or "watched").strip().lower()
        if key not in mapping:
            return {"ok": False, "error": f"不支持的操作：{action}"}
        completed = mapping[key]
        updated = 0
        failed = 0
        seen: list[int] = []
        for raw in (file_ids or []):
            try:
                fid = int(raw)
            except (TypeError, ValueError):
                continue
            if fid in seen:
                continue
            seen.append(fid)
            result = self._set_watch_state(fid, completed, sync_watched=False)
            if result.get("ok"):
                updated += 1
            else:
                failed += 1
        # 批量标记只在这里同步一次：逐条同步会把整部剧重扫几百遍
        if completed and updated:
            try:
                if db.get_int("auto_sync_watched", 1):
                    importer.sync_watched_from_progress()
            except Exception:
                pass
        return {"ok": True, "action": key, "completed": completed,
                "updated": updated, "failed": failed, "total": len(seen)}

    # ---------- 数据备份 / 恢复（v0.1.6，见 app/backup.py） ----------
    def export_backup(self, path: str = "") -> dict:
        """导出 9 张表到 JSON；path 为空时写到 <数据目录>/backups/。"""
        return backup.export_to_json(path or None)

    def import_backup(self, path: str, mode: str = "merge") -> dict:
        """从 JSON 恢复；mode=merge 仅新增 / overwrite 整库覆盖，恢复前自动备份。"""
        return backup.restore_from_json(path, mode)

    def list_backups(self) -> list[dict]:
        return backup.list_backups()

    def export_table(self, kind: str = "history") -> dict:
        """把历史 / 看过的列表 / 媒体库导成 CSV 到 <数据目录>/exports/。"""
        return backup.export_csv(kind)

    def export_nfo(self) -> dict:
        """按作品导出 Kodi tvshow.nfo 到 <数据目录>/exports/nfo/（不写视频目录）。"""
        return backup.export_nfo()

    def open_export_folder(self) -> dict:
        """打开导出目录，方便用户取走 CSV / NFO。"""
        path = Path(config.DATA_DIR) / backup.EXPORT_DIR_NAME
        try:
            path.mkdir(parents=True, exist_ok=True)
            os.startfile(str(path))
            return {"ok": True, "path": str(path)}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def get_history(self, limit: int = 100) -> list[dict]:
        """历史记录按「每个作品只显示最新一次会话」去重。

        只是展示层收拢：``watch_sessions`` 里所有旧会话**原样保留**，
        人工删除入口仍只作用于用户点中的那一条。分组键优先用作品标题
        （中文名 > 推断名），同一部剧的不同集因此只留最新一条；没有标题
        的（如外部播放）退回 ``file_id`` / ``-id``，避免彼此被误合并。
        """
        return blacklist.filter_rows(
            db.rows(
                "SELECT s.*, f.filename, "
                f"{_display_title_expr()} AS display_title, "
                "f.season_no, f.episode_no, f.path "
                "FROM watch_sessions s LEFT JOIN media_files f ON f.id = s.file_id "
                "WHERE s.id IN ("
                "  SELECT MAX(t.id) FROM ("
                "    SELECT s2.id AS id, COALESCE("
                "      NULLIF(TRIM(COALESCE(f2.title_cn, f2.title_guess)), ''),"
                "      'file::' || COALESCE(CAST(s2.file_id AS TEXT), CAST(-s2.id AS TEXT))"
                "    ) AS work_key"
                "    FROM watch_sessions s2 LEFT JOIN media_files f2 ON f2.id = s2.file_id"
                "  ) t GROUP BY t.work_key"
                ") ORDER BY s.started_at DESC LIMIT ?",
                (int(limit),),
            ),
            keys=("display_title", "filename"),
        )

    def delete_history_session(self, session_id) -> dict:
        """人工删除单条观看会话；只删这一行，绝不触碰文件、进度或看过的列表。

        历史记录没有「自动清理」：本方法是 watch_sessions 唯一的删除入口，
        只能由用户在历史页点「删除」并二次确认后调用。
        """
        try:
            sid = int(session_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "记录编号无效", "deleted": 0}
        row = db.row("SELECT id FROM watch_sessions WHERE id = ?", (sid,))
        if not row:
            return {"ok": False, "error": "记录不存在或已删除", "deleted": 0}
        db.execute("DELETE FROM watch_sessions WHERE id = ?", (sid,))
        return {"ok": True, "deleted": 1, "kept_progress": True, "kept_files": True}

    def get_watched_list(self, limit: int = 500, keyword: str = "") -> list[dict]:
        """看过的列表：按作品名 / 中文名 / 导入原文 / 备注搜索；limit <= 0 表示全部。

        LIKE 的 % / _ / \\ 一律按字面量处理，避免关键词把列表放大成全表。
        黑名单在 Python 侧过滤（这张表只有几百行）：命中名称的条目不展示，
        但**不删行**——关掉开关立刻全部回来。
        """
        try:
            size = int(limit)
        except (TypeError, ValueError):
            size = 500
        kw = str(keyword or "").strip()
        conditions = ["1=1"]
        params: list = []
        if kw:
            escaped = kw.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")
            like = f"%{escaped}%"
            conditions.append(
                "(title LIKE ? ESCAPE '\\' OR COALESCE(title_cn,'') LIKE ? ESCAPE '\\' "
                "OR COALESCE(raw_text,'') LIKE ? ESCAPE '\\' "
                "OR COALESCE(note,'') LIKE ? ESCAPE '\\')"
            )
            params.extend([like] * 4)
        sql = "SELECT * FROM watched_list WHERE " + " AND ".join(conditions) + " ORDER BY id DESC"
        rows = blacklist.filter_rows(
            db.rows(sql, tuple(params)), keys=("title", "title_cn", "raw_text")
        )
        return rows[:size] if size > 0 else rows

    # ---- 看过的列表 → 本地目录：只读匹配 + 资源管理器跳转 ------------------
    @staticmethod
    def _existing_folder(folder: str, roots: list[str]) -> str:
        """发布目录若已被移走/改名，退到最近一层仍存在的上级作品目录。

        目录本身恰好就是扫描根（文件直接放在根里）是合法的，仍原样返回；
        **向上回退时不会退到扫描根**，也不会跨出扫描根，避免打开整个大盘。
        最多向上找 2 层，不存在的分支一律返回空串（按钮就不显示）。
        """
        safe, _why = file_ops.is_safe_directory(folder, roots)
        if safe:
            return folder
        try:
            p = Path(folder)
            root_paths = [Path(r).resolve() for r in roots if str(r or "").strip()]
            parent = p.parent
        except (OSError, ValueError):
            return ""
        for _ in range(2):
            if parent == p:
                return ""
            try:
                resolved_parent = parent.resolve()
            except OSError:
                return ""
            # 比较时才 resolve（Windows 可能给短名），返回给调用方的始终是原始长路径
            if any(resolved_parent == root for root in root_paths):
                return ""
            if not any(resolved_parent.is_relative_to(root) for root in root_paths):
                return ""
            safe, _why = file_ops.is_safe_directory(str(parent), roots)
            if safe:
                return str(parent)
            p, parent = parent, parent.parent
        return ""

    @staticmethod
    def _watched_folder_for(row: dict, media: list[dict], roots: list[str]) -> str:
        """这部作品在本地最可能的发布目录；匹配不到或目录不安全时返回空串。

        复用追剧列表同一套「关键词优先级首个命中即停」匹配，避免另写一套搜索。
        一部剧偶尔散在多个目录，取命中文件最多的那个。
        """
        # dict.fromkeys 保序去重：从播放记录同步的条目 title_cn 会回退成 title，
        # 两者相同；不去重就会对每一行白跑一整轮全库匹配。
        titles = dict.fromkeys((str(row.get("title") or "").strip(),
                                str(row.get("title_cn") or "").strip()))
        for title in titles:
            if not title:
                continue
            _count, files, _keyword = watchlist.match_files(title, media)
            if not files:
                continue
            counts: dict[str, int] = {}
            for f in files:
                folder = os.path.dirname(str(f.get("path") or ""))
                if folder:
                    counts[folder] = counts.get(folder, 0) + 1
            for folder, _ in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0].lower())):
                existing = Api._existing_folder(folder, roots)
                if existing:
                    return existing
        return ""

    @staticmethod
    def _scan_roots() -> list[str]:
        return [str(r["path"]) for r in db.rows("SELECT path FROM directories")]

    def watched_folders(self) -> dict:
        """看过的列表每行 -> 匹配到的本地目录（未匹配的行不出现在字典里）。

        只用来决定「打开文件夹」按钮是否出现；真正的打开动作仍由
        ``open_watched_folder`` 按 id 重新计算并二次校验，**前端不传路径**。
        """
        rows = db.rows("SELECT id, title, title_cn FROM watched_list")
        media = watchlist.media_index()          # 整批只建一次索引，不是每行一次
        roots = self._scan_roots()
        folders: dict[int, str] = {}
        # 「从播放记录同步」按集写入，一整部剧可能有几十条同名/同中文名记录。
        # 一次调用内按 (title, title_cn) 复用匹配结果，避免 N 条重复扫全库；
        # 只缓存在本次调用里，数据变更后下次调用自然重算，不会有陈旧按钮。
        by_title: dict[tuple[str, str], str] = {}
        for row in rows:
            key = (str(row.get("title") or "").strip(),
                   str(row.get("title_cn") or "").strip())
            if key not in by_title:
                by_title[key] = self._watched_folder_for(row, media, roots)
            folder = by_title[key]
            if folder:
                folders[int(row["id"])] = folder
        return {"ok": True, "folders": folders}

    def open_watched_folder(self, item_id: int) -> dict:
        """用文件资源管理器打开该作品所在的本地目录；只读打开，不改任何文件。"""
        try:
            rid = int(item_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "条目编号无效"}
        row = db.row("SELECT id, title, title_cn FROM watched_list WHERE id = ?", (rid,))
        if not row:
            return {"ok": False, "error": "这条记录已不存在"}
        roots = self._scan_roots()
        folder = self._watched_folder_for(row, watchlist.media_index(), roots)
        if not folder:
            return {"ok": False, "error": "没有匹配到扫描目录里的对应作品，无法跳转"}
        safe, why = file_ops.is_safe_directory(folder, roots)
        if not safe:
            return {"ok": False, "error": why or "目录校验未通过"}
        if not hasattr(os, "startfile"):
            return {"ok": False, "error": "当前系统不支持打开资源管理器"}
        try:
            os.startfile(folder)           # 不是 shell 命令，无法被拼接注入
            return {"ok": True, "path": folder}
        except OSError as exc:
            return {"ok": False, "error": str(exc)}

    @staticmethod
    def _sync_media_titles(row: dict, new_name: str) -> int:
        """把「看过的列表」里的改名回写给媒体库，让历史记录 / 剧集墙跟着变。

        历史记录的标题读的是 ``media_files``（``title_cn`` > ``title_guess``），
        而 ``update_watched`` 只改 ``watched_list``；两张表没有外键，改名不传播
        时就会出现「看过的列表已经是新名字、历史记录还是老名字」。

        定位方式按可靠性排序，**任一命中即停**，不做多路并集：

        1. 用改名前的 ``title_cn`` / ``title`` 与媒体行的 ``display_title`` 精确
           相等（同步生成的 watched 行，其标题本来就取自这个表达式）；
        2. 同上但忽略季号（仅当该行没有季号时）。

        季号必须对得上才改：一部剧的第 1 季和第 2 季常常共用同一个中文名，
        不按季过滤会把另一季的文件名一起改掉。命中行数超过上限直接放弃，
        宁可不同步也不能一次改掉半个库。
        """
        name = str(new_name or "").strip()
        if not name:
            return 0
        olds: list[str] = []
        for key in ("title_cn", "title"):
            value = str(row.get(key) or "").strip()
            if value and value.lower() not in {x.lower() for x in olds}:
                olds.append(value)
        if not olds:
            return 0

        def _season_key(value) -> int:
            try:
                return int(value or 0) or 1      # 无季标记统一算第 1 季
            except (TypeError, ValueError):
                return 1

        want_season = _season_key(row.get("season_no"))
        media = watchlist._media_haystacks()
        hit: list[int] = []
        for old in olds:
            hit = []
            for m in media:
                if str(m.get("display_title") or "").strip().lower() != old.lower():
                    continue
                if _season_key(m.get("season_no")) != want_season:
                    continue
                hit.append(int(m["id"]))
            if hit:
                break
        if not hit or len(hit) > 300:
            return 0
        marks = ",".join("?" * len(hit))
        # match_by='user' 是「人工结果」标记：后续刮削（含强制重刮）据此跳过，
        # 否则下一次自动补中文名就会把用户改的名字覆盖回去。
        with db.session(immediate=True) as conn:
            cur = conn.execute(
                f"UPDATE media_files SET title_cn = ?, match_by = 'user' "
                f"WHERE id IN ({marks})",
                (name[:120], *hit),
            )
            return max(0, cur.rowcount)

    def update_watched(self, item_id: int, title: str | None = None,
                      title_cn: str | None = None) -> dict:
        """行内改名。None = 不改该字段；中文名传空串表示清空。

        用户手改的中文名按 ``source='user'`` 记住，下次导入同名作品自动命中；
        ``raw_text`` 是导入原文，始终保留不改。

        改完会尝试把新名字**同步到媒体库**（见 ``_sync_media_titles``），
        这样历史记录与剧集墙不会停留在旧名字上。
        """
        try:
            rid = int(item_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "记录编号无效"}
        row = db.row("SELECT * FROM watched_list WHERE id = ?", (rid,))
        if not row:
            return {"ok": False, "error": "记录不存在"}
        new_title = row["title"] if title is None else str(title).strip()
        if not new_title:
            return {"ok": False, "error": "作品名不能为空"}
        changed = title is not None or title_cn is not None
        if title_cn is None:
            new_cn = row["title_cn"]
        else:
            new_cn = str(title_cn).strip() or None
        # 旧版前端在改名时把旧的中文名原样回传；若那个值是发布组 / 压制参数串
        # （``My DressUp Darling KKTV AAC2 0 -BlackTV``），它会顺着学习词典把
        # 其它文件的中文名一起污染。这里统一当空处理，既不写库也不记词典。
        if changed and new_cn and textmatch.looks_like_release(new_cn):
            new_cn = None
        if not changed:
            match_by = row["match_by"]          # 两个字段都没动，原样保留
        elif new_cn:
            # 用户主动改名一律记成人工结果（即使中文名与作品名相同）：
            # ``apply_to_watched`` 的自动补名条件包含 ``title_cn = title``，
            # 不标 user 的话下一次「外文补中文」就会把用户改的名字覆盖回去。
            match_by = "user"
        else:
            match_by = "none"
        db.execute(
            "UPDATE watched_list SET title = ?, title_cn = ?, match_by = ? WHERE id = ?",
            (new_title, new_cn, match_by, rid),
        )
        learned = False
        if new_cn and new_cn != new_title:
            metadata.remember(new_title, new_cn, source="user")
            learned = True
        # 作品名变了：封面记录也跟着挪。这条列表的封面键就是 title 本身
        # （不像剧集墙走 title_cn），不迁移的话改一次名封面就"消失"了。
        if title is not None and new_title != str(row.get("title") or ""):
            try:
                covers.rename_cover_record(row.get("title"), new_title)
            except Exception:                    # 封面迁移失败不能连累改名
                pass
        # 剧集墙里「看过 · 本地暂无文件」的合成卡是按 title_cn 展示的，用户在那里
        # 改名会同时写 title 与 title_cn；中文名键下的封面也一起挪，否则图会丢。
        old_cn = str(row.get("title_cn") or "").strip()
        if new_cn and old_cn and new_cn != old_cn:
            try:
                covers.rename_cover_record(old_cn, new_cn)
            except Exception:
                pass
        display_new = new_cn or new_title
        display_old = str(row.get("title_cn") or row.get("title") or "").strip()
        media_updated = 0
        if display_new != display_old:
            try:
                media_updated = self._sync_media_titles(row, display_new)
            except Exception:                    # 同步失败不能连累改名本身
                media_updated = 0
        return {
            "ok": True, "learned": learned, "media_updated": media_updated,
            "row": db.row("SELECT * FROM watched_list WHERE id = ?", (rid,)),
        }

    def set_watched_season(self, item_id: int, season_no=None) -> dict:
        """行内改「第几季」。只动 season_no，不改作品名/中文名/原文/集数。

        留空、0、— 表示清空（NULL）；允许「2」「S2」「第2季」这类输入，抽数字。
        改名走 ``update_watched``，两个入口互不干扰。
        """
        try:
            rid = int(item_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "记录编号无效"}
        if not db.row("SELECT id FROM watched_list WHERE id = ?", (rid,)):
            return {"ok": False, "error": "记录不存在"}
        raw = str(season_no if season_no is not None else "").strip()
        if not raw or raw in ("0", "—", "-", "无"):
            value = None
        else:
            # 负数/带符号数字不是合法季数，别让 \d+ 把 "-3" 削成 3
            if re.search(r"[-+]", raw):
                return {"ok": False, "error": "季数请填正整数，留空表示清空"}
            m = re.search(r"\d+", raw)
            if not m:
                return {"ok": False, "error": "季数请填数字，留空表示清空"}
            value = int(m.group())
            if not 1 <= value <= 999:
                return {"ok": False, "error": "季数需在 1–999 之间"}
        db.execute("UPDATE watched_list SET season_no = ? WHERE id = ?", (value, rid))
        return {
            "ok": True,
            "row": db.row("SELECT * FROM watched_list WHERE id = ?", (rid,)),
        }

    def delete_watched(self, item_id: int) -> dict:
        """从看过的列表删掉一行；自动同步补进来的行要记墓碑，否则会被加回来。"""
        try:
            iid = int(item_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "无效的记录 ID"}
        row = db.row(
            "SELECT title, season_no, source FROM watched_list WHERE id = ?", (iid,))
        db.execute("DELETE FROM watched_list WHERE id = ?", (iid,))
        if row and str(row.get("source") or "") == "playback":
            importer.mark_sync_ignored(row.get("title"), row.get("season_no"))
        return {"ok": True}

    def clean_watched_list(self, dry_run: bool = False) -> dict:
        """手动清洗旧版解析器留下的脏标题；dry_run=True 只预览不写库。"""
        flag = dry_run in (True, 1, "1", "true", "on")
        return importer.clean_watched_rows(dry_run=flag)

    def sync_watched_from_history(self) -> dict:
        """手动把「已看完」的播放记录回补进看过的列表；幂等，非定时任务。"""
        return importer.sync_watched_from_progress()

    def sync_watched_auto(self) -> dict:
        """打开「看过的列表」时的静默补同步（前端兜底，不是用户点按钮）。

        主通道是守护侧「某集判定看完即同步」；这里覆盖守护没运行、那次写库失败、
        以及旧版本里看过但从未同步过的记录。8 秒节流：切页 / 编辑标题都会重渲染
        列表，没必要每次都扫一遍已完成的播放记录。
        """
        global _AUTO_SYNC_AT
        if not db.get_int("auto_sync_watched", 1):
            return {"ok": True, "disabled": True, "added": 0, "updated": 0}
        now = time.monotonic()
        if now - _AUTO_SYNC_AT < _AUTO_SYNC_INTERVAL:
            return {"ok": True, "throttled": True, "added": 0, "updated": 0}
        _AUTO_SYNC_AT = now
        return importer.sync_watched_from_progress()

    def get_media_files(self, keyword: str = "", limit: int = 300) -> list[dict]:
        like = f"%{keyword.strip()}%"
        ban_sql, ban_params = blacklist.sql_clause("f")
        sql = (
            f"SELECT f.*, {_display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE (f.filename LIKE ? OR COALESCE(f.title_guess,'') LIKE ? "
            "OR COALESCE(f.title_cn,'') LIKE ? OR COALESCE(f.custom_title,'') LIKE ?)"
        )
        if ban_sql:
            sql += " AND " + ban_sql
        sql += " ORDER BY f.id DESC LIMIT ?"
        return db.rows(sql, (like, like, like, like, *ban_params, int(limit)))

    @staticmethod
    def _media_filters(options: dict | None) -> tuple[str, list]:
        """平铺列表与树状视图共用的筛选条件；用户输入只做参数绑定，绝不拼进 SQL。"""
        opt = options or {}
        keyword = str(opt.get("keyword") or "").strip()
        # LIKE 的 % / _ / \ 是通配符或转义符，用户输入的关键词一律按字面量处理
        escaped = keyword.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")
        like = f"%{escaped}%"
        try:
            directory_id = int(opt.get("directory_id") or 0)
        except (TypeError, ValueError):
            directory_id = 0
        match_state = str(opt.get("match_state") or "").strip().lower()

        conditions = ["1=1"]
        params: list = []
        if keyword:
            conditions.append(
                "(f.filename LIKE ? ESCAPE '\\' OR COALESCE(f.title_guess,'') LIKE ? ESCAPE '\\' "
                "OR COALESCE(f.title_cn,'') LIKE ? ESCAPE '\\' "
                "OR COALESCE(f.custom_title,'') LIKE ? ESCAPE '\\' "
                "OR COALESCE(f.title_raw,'') LIKE ? ESCAPE '\\' "
                "OR COALESCE(f.path,'') LIKE ? ESCAPE '\\')"
            )
            params.extend([like] * 6)
        if directory_id > 0:
            conditions.append("f.dir_id = ?")
            params.append(directory_id)
        if match_state == "matched":
            conditions.append("f.title_cn IS NOT NULL AND f.title_cn <> ''")
        elif match_state == "unmatched":
            conditions.append("COALESCE(f.title_cn,'') = ''")
        elif match_state == "progress":
            conditions.append("COALESCE(p.position_ms, 0) > 0")
        # 视频黑名单：媒体库 / 剧集墙 / 剧集展示 / 扫描结果共用这一处筛选，
        # 因此开关一关就整体恢复，不需要每个视图各写一遍。
        ban_sql, ban_params = blacklist.sql_clause("f")
        if ban_sql:
            conditions.append(ban_sql)
            params.extend(ban_params)
        # 有 / 无封面：SQL 无法表达封面解析（缓存 + subjects + 随包资产 + 模糊兜底），
        # 先按上面已确定的条件查出候选文件的标题，解析出真有图的 file id，再回填
        # f.id IN / NOT IN。因此分页 total 与卡片显示的是同一套判断，不会错位。
        if match_state in ("with_cover", "no_cover"):
            candidates = db.rows(
                "SELECT f.id, f.dir_id, f.path, f.title_cn, f.title_guess, f.title_raw, "
                "f.filename, f.season_no, f.episode_no, "
                f"{_display_title_expr()} AS display_title "
                "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
                "WHERE " + " AND ".join(conditions),
                tuple(params),
            )
            covered = _covered_ids_from_rows(
                candidates, Api._work_labels(), Api._directory_options())
            if covered:
                marks = ",".join("?" for _ in covered)
                op = "IN" if match_state == "with_cover" else "NOT IN"
                conditions.append(f"f.id {op} ({marks})")
                params.extend(sorted(covered))
            elif match_state == "with_cover":
                conditions.append("0=1")   # 没有任何有封面的文件
        return " AND ".join(conditions), params

    @staticmethod
    def _matched_count() -> int:
        return int(db.scalar(
            "SELECT COUNT(*) FROM media_files WHERE title_cn IS NOT NULL AND title_cn <> ''"
        ) or 0)

    @staticmethod
    def _directory_options() -> list[dict]:
        return db.rows("SELECT id, path, file_count AS files FROM directories ORDER BY id")

    def get_media_files_page(self, options: dict | None = None) -> dict:
        """全量文件浏览：返回筛选后的总数与当前页数据；page_size <= 0 表示一次取全部。

        前端「扫描结果 / 媒体库」共用此接口，避免 400 条硬上限截掉扫描到的文件。
        """
        opt = options or {}
        cache_key = ("files", json.dumps(opt, sort_keys=True, ensure_ascii=False),
                     _db_signature())
        cached = _cache_get(cache_key)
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
        ban_sql, ban_params = blacklist.sql_clause("f")
        total_all = int(db.scalar(
            "SELECT COUNT(*) FROM media_files f" + (f" WHERE {ban_sql}" if ban_sql else ""),
            tuple(ban_params),
        ) or 0)
        where, params = self._media_filters(opt)

        total = int(db.scalar(
            "SELECT COUNT(*) FROM media_files f "
            "LEFT JOIN watch_progress p ON p.file_id = f.id WHERE " + where,
            tuple(params),
        ) or 0)
        order = _MEDIA_SORTS.get(
            str(opt.get("sort") or "newest").strip().lower(), _MEDIA_SORTS["newest"]
        )
        sql = (
            f"SELECT f.*, {_display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE " + where + " ORDER BY " + order
        )
        query_params = list(params)
        if size > 0:
            sql += " LIMIT ? OFFSET ?"
            query_params.extend([size, (page - 1) * size])
        rows = db.rows(sql, tuple(query_params))
        # SQL 粗筛对连接符不敏感（FC2-PPV 匹配不到词表里的 FC2PPV），
        # 这一层再按归一化名称精确过一遍；条数同步扣减，避免「本页只剩 197 条」这类错位。
        kept = blacklist.filter_rows(rows)
        dropped = len(rows) - len(kept)
        rows = kept
        if size > 0:
            total = max(0, total - dropped)
            pages = max(1, (total + size - 1) // size)
            offset = (page - 1) * size
            first = offset + 1 if offset < total else 0
            last = min(offset + size, total) if first else 0
        else:
            pages, first, last = 1, (1 if total else 0), total
        _attach_versions(rows)
        return _cache_put(cache_key, {
            "ok": True, "rows": rows, "total": total, "total_all": total_all,
            "matched": self._matched_count(), "page": page, "page_size": size, "pages": pages,
            "from": first, "to": last,
            "directories": self._directory_options(),
        })

    def get_media_tree(self, options: dict | None = None) -> dict:
        """树状视图：按「作品 → 季 → 集」或「目录 → 子目录 → 文件」分组。

        与平铺列表共用同一套搜索 / 目录 / 匹配状态筛选，但**不受每页条数限制**：
        树是对当前筛选结果的全部文件做分组，节点默认折叠，展开才渲染文件行。
        结果按「选项 + 数据库签名」缓存：来回切视图不再重算分组（实测省 0.3~0.5s）。
        """
        opt = options or {}
        opt_json = json.dumps(opt, sort_keys=True, ensure_ascii=False)
        cache_key = ("tree", opt_json, _db_signature())
        cached = _cache_get(cache_key)
        if cached is not None:
            return cached
        view_fp = (opt_json, _view_fingerprint())
        disk = _view_cache_get("tree", view_fp)
        if disk is not None:
            return _cache_put(cache_key, disk)
        where, params = self._media_filters(opt)
        rows = db.rows(
            "SELECT f.id, f.dir_id, f.path, f.filename, f.size, f.title_raw, "
            "f.title_guess, f.title_cn, f.match_by, f.season_no, f.episode_no, f.year, "
            f"f.status, f.deleted_at, {_display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE " + where + " ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC",
            tuple(params),
        )
        # 目录名派生的分组标题只能在这一层判断：文件名里可能没有黑名单词，
        # 但发布目录名里有（用户反馈的「剧集墙还能看到」就是这么漏的）。
        rows = blacklist.filter_rows(rows)
        directories = self._directory_options()
        tree = library_tree.build_tree(rows, str(opt.get("mode") or "series"),
                                       directories, self._work_labels())
        groups = self._prune_blacklisted_groups(tree.get("groups") or [])
        if len(groups) != len(tree.get("groups") or []):
            tree = {**tree, "groups": groups}
        result = {
            "ok": True, **tree,
            "total_all": int(db.scalar("SELECT COUNT(*) FROM media_files") or 0),
            "matched": self._matched_count(),
            "directories": directories,
        }
        _view_cache_put("tree", view_fp, result)
        return _cache_put(cache_key, result)

    @staticmethod
    def _prune_blacklisted_groups(groups: list[dict]) -> list[dict]:
        """按分组标题（作品名 / 目录名 / 季目录名）再筛一遍黑名单。

        只筛标题，不动组内文件：文件行已经被 SQL + :func:`blacklist.filter_rows`
        过滤过；这里补的是「文件名里没有、目录名里才有」那一类。

        季子节点也要看：作品目录可能叫 ``合集``、季目录才叫 ``三上悠亜 精选``，
        此时卡片标题干净、子标题带词，漏看就等于没过滤。
        """
        if not blacklist.active():
            return groups
        kept: list[dict] = []
        for group in groups:
            names: list[object] = [group.get("label"), group.get("sub")]
            for child in group.get("children") or []:
                if isinstance(child, dict):
                    names.append(child.get("label"))
            if blacklist.hit(*names):
                continue
            kept.append(group)
        return kept

    # ---- 作品改名：展示名 + 入库搜索名，绝不碰播放记录 / 磁盘文件 -----------
    @staticmethod
    def _work_labels() -> dict:
        """读用户手改的作品名映射；内容损坏时静默降级为空，不影响浏览。"""
        try:
            data = json.loads(db.get_setting(_WORK_LABELS_KEY, "{}") or "{}")
        except (TypeError, ValueError):
            return {}
        if not isinstance(data, dict):
            return {}
        return {str(k): str(v).strip()[:60] for k, v in data.items()
                if str(k).strip() and str(v).strip()}

    def rename_work(self, group_id: str, new_label: str, reset: bool = False) -> dict:
        """给一个作品分组改名（或清空恢复自动名称）。

        ``group_id`` 必须是树里返回的 ``series::...`` 节点 id。改名做两件事：

        1. 写 ``work_labels_json`` —— 树 / 剧集墙的分组 label 用；
        2. 把新名字写进组内所有 media_files 行的 ``custom_title`` —— 搜索框与
           平铺列表 / 历史读它，于是「改名后输入新名能搜到」成立。

        刻意**不碰** ``title_cn``：分组键、封面键、追剧匹配、自动刮削仍走原名，
        一处改名不会牵动这四个系统。``custom_title`` 只在按 gid 反查到的本组
        文件上写，reset 时清空即恢复自动名称。播放记录与磁盘文件一律不动。
        """
        gid = str(group_id or "").strip()
        if not gid.startswith("series::"):
            return {"ok": False, "error": "只能修改作品分组的名称"}
        label = str(new_label or "").strip()[:60]
        labels = self._work_labels()
        if reset or not label:
            labels.pop(gid, None)
        elif not re.search(r"[\u4e00-\u9fffA-Za-z0-9]", label):
            return {"ok": False, "error": "名称里至少要有一个文字或数字"}
        else:
            labels[gid] = label
        db.set_setting(_WORK_LABELS_KEY, json.dumps(labels, ensure_ascii=False))

        # 反查必须在写 work_labels 之前？不必：分组键不含 custom_title 也不含
        # work_labels，gid 稳定。写库失败不能连累改名本身，故整段吞异常。
        synced = 0
        try:
            file_ids = self._series_member_ids(gid)
            if file_ids:
                marks = ",".join("?" * len(file_ids))
                value = None if (reset or not label) else label
                with db.session(immediate=True) as conn:
                    cur = conn.execute(
                        f"UPDATE media_files SET custom_title = ? WHERE id IN ({marks})",
                        (value, *file_ids),
                    )
                    synced = max(0, cur.rowcount)
        except Exception:
            synced = 0
        return {"ok": True, "group_id": gid, "label": label,
                "labels": labels, "synced": synced}

    # ---- 人工清理：历史记录 / 已看完剧集的本地文件 -------------------------
    @staticmethod
    def _normalize_ids(file_ids) -> list[int]:
        if file_ids is None:
            return []
        if isinstance(file_ids, (int, float, str)):
            file_ids = [file_ids]
        out: list[int] = []
        try:
            iterator = iter(file_ids)
        except TypeError:
            return out
        for value in iterator:
            try:
                fid = int(value)
            except (TypeError, ValueError):
                continue
            if fid > 0 and fid not in out:
                out.append(fid)
        return out

    @staticmethod
    def _full_series_tree() -> dict:
        """不带筛选地重建「作品 → 季 → 集」分组，用于后端独立校验整部剧是否看完。"""
        rows = db.rows(
            "SELECT f.id, f.dir_id, f.path, f.filename, f.size, f.title_raw, "
            "f.title_guess, f.title_cn, f.match_by, f.season_no, f.episode_no, f.year, "
            f"f.status, f.deleted_at, {_display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC"
        )
        return library_tree.build_tree(rows, "series", Api._directory_options(),
                                      Api._work_labels())

    @classmethod
    def _find_series_group(cls, group_id: str) -> dict | None:
        for group in cls._full_series_tree().get("groups", []):
            if group.get("id") == group_id:
                return group
        return None

    @classmethod
    def _series_member_ids(cls, group_id: str) -> list[int]:
        """反查一个作品分组下的全部媒体文件 id（供改名写库用）。

        分组键由 title_cn / 文件夹 / guess 计算，``custom_title`` 不参与，所以
        写完新名后同一个 gid 仍指向同一批文件。树在展示层把同 (季,集) 的多个
        版本合并了：主条目留在 ``files``，其余版本挂在 ``versions[].file_id``，
        这里两处都收，避免只改到一个版本。命中超过上限直接放弃（宁可不同步，
        也不能一次改掉半个库）。
        """
        group = cls._find_series_group(group_id)
        if not group:
            return []
        ids: list[int] = []
        seen: set[int] = set()

        def walk(node: dict) -> None:
            for item in node.get("files") or []:
                fid = item.get("id")
                if fid is not None:
                    fid = int(fid)
                    if fid not in seen:
                        seen.add(fid)
                        ids.append(fid)
                for ver in item.get("versions") or []:
                    vid = ver.get("file_id")
                    if vid is not None:
                        vid = int(vid)
                        if vid not in seen:
                            seen.add(vid)
                            ids.append(vid)
            for child in node.get("children") or []:
                walk(child)

        walk(group)
        return ids if len(ids) <= 300 else []

    @staticmethod
    def _delete_candidate(fid: int) -> dict:
        """列出一个待删文件并给出能否删除的理由；只读，不改任何东西。"""
        row = db.row(
            "SELECT f.id, f.filename, f.path, f.size, f.status, f.deleted_at, "
            f"{_display_title_expr()} AS display_title, "
            "COALESCE(p.completed, 0) AS completed "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE f.id = ?",
            (fid,),
        )
        if not row:
            return {"id": fid, "filename": "", "path": "", "size": 0,
                    "display_title": "", "deletable": False, "reason": "记录不存在"}
        path = str(row["path"] or "")
        safe, why = file_ops.is_safe_video_path(path)
        exists = False
        if safe:
            try:
                exists = Path(path).is_file()
            except OSError:
                exists = False
        if row["deleted_at"]:
            reason = "本地文件已移入回收站"
        elif str(row["status"] or "") == "external":
            reason = "外部打开记录没有本地文件路径"
        elif int(row["completed"] or 0) != 1:
            reason = "这一集还没看完"
        elif not safe:
            reason = why
        elif not exists:
            reason = "文件不存在或已被移动"
        else:
            reason = ""
        return {
            "id": int(row["id"]), "filename": row["filename"], "path": path,
            "size": int(row["size"] or 0), "display_title": row["display_title"],
            "deletable": not reason, "reason": reason,
        }

    def get_delete_candidates(self, file_ids=None, group_id: str = "") -> dict:
        """删除前的清单预览：给界面确认框列出完整路径，并标出哪些能删。

        group_id 非空时按整部作品取文件，并强制要求「全部集都已看完」。
        """
        gid = str(group_id or "").strip()
        title = ""
        if gid:
            group = self._find_series_group(gid)
            if not group:
                return {"ok": False, "error": "找不到该作品分组，请刷新后重试", "files": []}
            if not group.get("all_done"):
                return {"ok": False, "error": "这部作品还有未看完的集数，不能删除本地文件", "files": []}
            ids = list(group.get("file_ids") or [])
            title = str(group.get("label") or "")
        else:
            ids = self._normalize_ids(file_ids)
        if not ids:
            return {"ok": False, "error": "没有可删除的本地文件", "files": []}
        if len(ids) > _MAX_DELETE_FILES:
            return {"ok": False, "error": f"一次最多处理 {_MAX_DELETE_FILES} 个文件，请分批操作",
                    "files": []}
        files = [self._delete_candidate(fid) for fid in ids]
        return {
            "ok": True, "group_id": gid, "title": title, "files": files,
            "deletable_count": sum(1 for f in files if f["deletable"]),
            "keeps_records": True,
        }

    def delete_local_files(self, file_ids=None, group_id: str = "") -> dict:
        """人工把已看完的本地视频文件移入回收站；**数据库零 DELETE**。

        只有界面二次确认后才会调用。成功的文件只 ``UPDATE deleted_at``，
        因此 watch_progress / watch_sessions / watched_list / media_files 全部保留，
        观看记录不会因为文件被删而自动消失。
        """
        ids = self._normalize_ids(file_ids)
        if not ids:
            return {"ok": False, "error": "没有选中文件", "deleted": 0,
                    "skipped": 0, "failed": 0, "errors": [], "kept_records": True}
        if len(ids) > _MAX_DELETE_FILES:
            return {"ok": False, "error": f"一次最多处理 {_MAX_DELETE_FILES} 个文件，请分批操作",
                    "deleted": 0, "skipped": 0, "failed": 0, "errors": [], "kept_records": True}
        gid = str(group_id or "").strip()
        if gid:
            group = self._find_series_group(gid)
            if not group:
                return {"ok": False, "error": "找不到该作品分组，请刷新后重试", "deleted": 0,
                        "skipped": 0, "failed": 0, "errors": [], "kept_records": True}
            if not group.get("all_done"):
                return {"ok": False, "error": "这部作品还有未看完的集数，已全部拒绝", "deleted": 0,
                        "skipped": 0, "failed": 0, "errors": [], "kept_records": True}
            allowed = set(group.get("file_ids") or [])
            if not set(ids).issubset(allowed):
                return {"ok": False, "error": "包含不属于该作品的文件，已全部拒绝", "deleted": 0,
                        "skipped": 0, "failed": 0, "errors": [], "kept_records": True}

        deleted = skipped = failed = 0
        errors: list[str] = []
        removed: list[int] = []
        for fid in ids:
            cand = self._delete_candidate(fid)
            if not cand["deletable"]:
                skipped += 1
                continue
            result = file_ops.trash_file(cand["path"])
            if not result.get("ok"):
                failed += 1
                if len(errors) < 8:
                    errors.append(f"{cand['filename']}：{result.get('error') or '删除失败'}")
                continue
            # 只打标记，绝不 DELETE：外键是 ON DELETE CASCADE，删行会连带清掉观看记录
            db.execute(
                "UPDATE media_files SET deleted_at = ?, updated_at = ? WHERE id = ?",
                (db.now(), db.now(), fid),
            )
            deleted += 1
            removed.append(fid)
        return {
            "ok": deleted > 0 and failed == 0, "deleted": deleted,
            "skipped": skipped, "failed": failed, "errors": errors,
            "file_ids": removed, "kept_records": True,
        }

    @staticmethod
    def _group_cover_titles(group: dict) -> list[str]:
        """取分组内文件已匹配的中文名 / 解析原名，作为封面标题回退候选（去重、限量）。"""
        seen, out = set(), []

        def walk(node: dict) -> None:
            for f in node.get("files") or []:
                for key in ("title_cn", "title_guess"):
                    value = str((f or {}).get(key) or "").strip()
                    if not value or value in seen:
                        continue
                    seen.add(value)
                    out.append(value)
                    if len(out) >= 12:
                        return
            for child in node.get("children") or []:
                walk(child)
                if len(out) >= 12:
                    return

        walk(group)
        return out

    @staticmethod
    def _listed_in_watched_list(group: dict, cover_titles: list[str],
                                matches: list[tuple[frozenset[int], str]]) -> bool:
        """该分组是否在「看过的列表」里被记为看过。

        两道条件缺一不可：① 列表条目确实匹配到了这个分组里的文件；
        ② 标题也对得上（见 :func:`_title_contains`）。只满足①会把
        《斯巴达克斯》标成《斯巴达300勇士》；只满足②在重名作品上会误标。
        """
        if not matches:
            return False
        ids = set(_group_file_ids(group))
        if not ids:
            return False
        names = [str(group.get("label") or ""), *cover_titles]
        for matched_ids, name in matches:
            if ids.isdisjoint(matched_ids):
                continue
            if _title_contains(names, name):
                return True
        return False

    @staticmethod
    def _card_clean_keyword(raw: str) -> str:
        """候选串 -> 可搜索的中文作品名；不像标题就返回空串。"""
        text = str(raw or "").strip()
        if not text or any(word in text for word in _CARD_NOISE_WORDS):
            return ""
        variants = textmatch.query_variants(text, 1)
        value = variants[0] if variants else text
        return value if _CARD_CJK_RE.search(value) else ""

    @staticmethod
    def _group_bracket_titles(group: dict) -> list[str]:
        """脏分组名时，从组内文件名 / 原始标题的括号里找真正的中文片名。"""
        seen, out = set(), []

        def walk(node: dict) -> None:
            for f in node.get("files") or []:
                for key in ("filename", "title_raw"):
                    raw = str((f or {}).get(key) or "")
                    for hit in _CARD_BRACKET_RE.findall(raw):
                        hit = hit.strip()
                        if hit and hit not in seen:
                            seen.add(hit)
                            out.append(hit)
                            if len(out) >= 12:
                                return
            for child in node.get("children") or []:
                walk(child)
                if len(out) >= 12:
                    return

        walk(group)
        return out

    @staticmethod
    def _card_latin_fallback(group: dict) -> str:
        """纯英文脏分组名的「查看分集」兜底词。

        目录名（label）常混进发布组 / 语言标记（XKSub、CHS JAP），拿整串去
        LIKE 命中 0 条，用户点「查看分集」看到空白。这里从**组内文件自己的字段**
        取一个真实存在、有区分度的英文词，且必须在组内多数文件里都出现，
        保证跳转后能看到分集。发布组 / 压制参数词先滤掉，避免用 XKSub 这种
        命中一大片无关作品。取不到就返回空串。
        """
        files: list[dict] = []

        def walk(node: dict) -> None:
            files.extend(node.get("files") or [])
            for child in node.get("children") or []:
                walk(child)

        walk(group)
        if not files:
            return ""
        count: dict[str, int] = {}
        for f in files:
            tokens: set[str] = set()
            for key in ("title_guess", "title_raw", "filename"):
                for raw in _LATIN_TOKEN_RE.findall(str(f.get(key) or "")):
                    low = raw.lower()
                    if (len(low) < 4 or low in _LATIN_SEARCH_NOISE
                            or textmatch.looks_like_release(raw)):
                        continue
                    tokens.add(low)
            for token in tokens:
                count[token] = count.get(token, 0) + 1
        if not count:
            return ""
        # 覆盖文件数优先，其次词更长更具体；至少要在一半以上文件里出现
        best = max(count.items(), key=lambda kv: (kv[1], len(kv[0])))
        return best[0] if best[1] >= max(1, len(files) // 2) else ""

    @staticmethod
    def _card_search_keyword(group: dict) -> str:
        """「查看分集」带去媒体库的搜索词。

        树分组偶尔会把 ``1.36G`` 这类文件大小当成分组名，直接用卡片标题
        会把媒体库搜成一片空白。依次退回：组内已匹配的中文名 ->
        文件名括号里的中文片名 -> 原始分组名。

        纯英文脏分组名（如 ``XKSub 5Hanayome``）没有中文候选，最后一级不能
        直接吐出带发布组 / 空格的 label（文件里其实是 ``[XKSub] 5Hanayome``，
        LIKE 全落空），要先试着从组内文件字段提取一个真实可命中的关键词。
        """
        label = str(group.get("label") or "").strip()
        variants = textmatch.query_variants(label, 1)
        first = variants[0] if variants else label
        for source in ([label], Api._group_cover_titles(group),
                       Api._group_bracket_titles(group)):
            for candidate in source:
                cleaned = Api._card_clean_keyword(candidate)
                if cleaned:
                    return cleaned
        # 全是无中文名 / 英文脏串：优先用文件里真实存在的关键词，再退回 label
        return Api._card_latin_fallback(group) or first or label

    @staticmethod
    def _watched_only_cards(match_state: str = "", keyword: str = "") -> list[dict]:
        """把「看过的列表」里本地没有对应文件的条目做成只读卡片。

        剧集墙默认合并本地作品 + 看过列表，让「看过但还没下载」的作品也能看到海报。
        有本地文件的条目由树卡片负责（会标「看过」），这里只补**没有**本地卡片的，避免重复。
        合成卡片 ``readonly=True``：没有集可看、没有文件可清理，但改名 / 评分 / 设定封面
        都是纯本地记录操作，前端在编辑模式下照常给出这三个按钮（用户要求）。
        """
        rows = db.rows(
            "SELECT id, title, title_cn, season_no FROM watched_list ORDER BY title_cn, title"
        )
        rows = blacklist.filter_rows(rows, keys=("title", "title_cn", "raw_text"))
        kw = str(keyword or "").strip().lower()
        # 同一部作品可能有多季 / 多条记录（一部番拆成 S1、S2 两行）。卡片按作品名折叠，
        # 改名必须整组一起改，否则改完一张卡会裂成「新名字 + 旧名字」两张。
        ids_by_key: dict[str, list[int]] = {}
        for row in rows:
            name = str(row.get("title_cn") or row.get("title") or "").strip()
            if not name:
                continue
            bucket = ids_by_key.setdefault(re.sub(r"\s+", "", name).lower(), [])
            rid = int(row.get("id") or 0)
            if rid > 0 and rid not in bucket:
                bucket.append(rid)
        cards: list[dict] = []
        seen: set[str] = set()
        for row in rows:
            title = str(row.get("title_cn") or row.get("title") or "").strip()
            if not title:
                continue
            key = re.sub(r"\s+", "", title).lower()
            if key in seen:
                continue
            seen.add(key)
            if kw and kw not in title.lower():
                continue
            # 状态筛选：无文件条目没有播放进度，matched/unmatched 按有无中文名，
            # with_cover/no_cover 交给上层统一封面解析后再过滤（这里先都保留）。
            if match_state == "progress":
                continue                      # 本地无文件 -> 无播放进度
            if match_state == "matched" and not str(row.get("title_cn") or "").strip():
                continue
            if match_state == "unmatched" and str(row.get("title_cn") or "").strip():
                continue
            cards.append({
                "id": int(row.get("id") or 0),
                "title": title,
                "search_keyword": title,
                "file_count": 0,
                "watched_count": 0,
                "playing_count": 0,
                "next_file_id": None,
                "season_count": 0,
                "seasons": [],
                "sub": "",
                "group_id": f"watched::{int(row.get('id') or 0)}",
                # 评分 / 标签按「作品」存，key 与卡片展示名同源；改名时整组一起改
                "work_key": f"watched::{title}",
                # 改名要改的是 watched_list 的这几行（可能是多季多条）
                "watched_ids": ids_by_key.get(key) or [int(row.get("id") or 0)],
                "all_done": False,
                "watch_state": "listed",
                "watched_listed": True,
                "removable_count": 0,
                "readonly": True,             # 前端据此隐藏「查看分集 / 清理本地文件」
                "_cover_titles": [title, str(row.get("title") or "").strip(),
                                  str(row.get("title_cn") or "").strip()],
            })
        return cards

    def get_poster_wall(self, options: dict | None = None) -> dict:
        """剧集墙：作品卡片（封面 + 季/集统计 + 续播集）。复用树分组，不另写一套搜索。

        结果按「选项 + 数据库签名」缓存：这两步（全表分组 + 195 张封面解析）
        原本要 1.1 秒，切一次视图就重算一遍是「打开剧集墙很慢」的主因。
        """
        opt = options or {}
        opt_json = json.dumps(opt, sort_keys=True, ensure_ascii=False)
        cache_key = ("wall", opt_json, _db_signature())
        # 指纹附带视图选项：不同 keyword / source / match_state 的结果不同，不能共用一份
        view_fp = (opt_json, _view_fingerprint())
        cached = _cache_get(cache_key)
        if cached is not None:
            return cached
        disk = _view_cache_get("wall", view_fp)
        if disk is not None:
            return _cache_put(cache_key, disk)
        source = str(opt.get("source") or "all").strip().lower()
        if source not in ("all", "local", "watched"):
            source = "all"
        match_state = str(opt.get("match_state") or "").strip().lower()
        keyword = str(opt.get("keyword") or "").strip().lower()
        where, params = self._media_filters(opt)
        rows = db.rows(
            "SELECT f.id, f.dir_id, f.path, f.filename, f.title_raw, f.title_guess, "
            "f.title_cn, f.match_by, f.season_no, f.episode_no, f.deleted_at, "
            f"{_display_title_expr()} AS display_title, "
            "p.position_ms, p.percent, p.completed, p.last_played_at "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE " + where + " ORDER BY f.filename COLLATE NOCASE ASC, f.id ASC",
            tuple(params),
        )
        rows = blacklist.filter_rows(rows)
        tree = library_tree.build_tree(rows, "series", self._directory_options(),
                                      self._work_labels())
        cover_entries = covers.subject_covers()
        # 「看过的列表」命中本地文件的记录：只在有数据时建一次索引（200ms），
        # 剧集墙本体有 20s 缓存，不会每次切视图都付这笔钱。
        watched_matches = _watched_list_matches()
        cards = []
        season_cards = []
        groups = self._prune_blacklisted_groups(tree.get("groups") or [])
        for group in groups:
            seasons = [c.get("label") for c in group.get("children", [])]
            watched_count = int(group.get("watched_count") or 0)
            playing_count = int(group.get("playing_count") or 0)
            all_done = bool(group.get("all_done"))
            cover_titles = self._group_cover_titles(group)
            listed = self._listed_in_watched_list(group, cover_titles, watched_matches)
            # 按季展开的卡片（P2-2）：同一部作品的每一季单独一张，封面沿用作品封面
            for node in group.get("children", []):
                s_files = int(node.get("file_count") or 0)
                s_watched = int(node.get("watched_count") or 0)
                s_playing = int(node.get("playing_count") or 0)
                if not s_files:
                    continue
                s_done = s_watched == s_files
                season_cards.append({
                    "title": f"{group.get('label', '')} · {node.get('label', '')}",
                    "work_title": group.get("label", ""),
                    "search_keyword": self._card_search_keyword(group),
                    "file_count": s_files,
                    "watched_count": s_watched,
                    "playing_count": s_playing,
                    "next_file_id": node.get("next_file_id"),
                    "season_no": int(node.get("season_no") or 0),
                    "season_count": len(seasons),
                    "seasons": seasons[:12],
                    "sub": node.get("sub", ""),
                    "group_id": node.get("id", ""),
                    # 评分/标签挂在作品上：季卡片共用作品的 key
                    "work_key": group.get("id", ""),
                    "all_done": s_done,
                    "watch_state": _watch_state(s_done, s_watched, s_playing, listed),
                    "watched_listed": listed,
                    "removable_count": sum(
                        1 for f in (node.get("files") or [])
                        if int(f.get("completed") or 0) == 1 and not f.get("deleted_at")
                    ),
                    "_cover_titles": cover_titles,
                })
            cards.append({
                "title": group.get("label", ""),
                "search_keyword": self._card_search_keyword(group),
                "file_count": group.get("file_count", 0),
                "watched_count": watched_count,
                "playing_count": playing_count,
                "next_file_id": group.get("next_file_id"),
                "season_count": len(seasons),
                "seasons": seasons[:12],
                "sub": group.get("sub", ""),
                "group_id": group.get("id", ""),
                "work_key": group.get("id", ""),
                "all_done": all_done,
                # 卡片「是否看过」标记：前端只认这个字符串，不在 JS 里重算优先级
                "watch_state": _watch_state(all_done, watched_count, playing_count, listed),
                "watched_listed": listed,
                "removable_count": int(group.get("removable_count") or 0),
                "_cover_titles": cover_titles,
            })
        # 只看过列表时不需要本地卡；全部/本地时保留本地卡做树分组。
        if source == "watched":
            cards = []
            season_cards = []
        if keyword:
            cards = [c for c in cards if keyword in c["title"].lower()]
            season_cards = [c for c in season_cards if keyword in c["title"].lower()]

        # 合并「看过的列表」里本地没有文件的作品（合成只读卡片）。
        # 去重口径：本地卡片（含其封面候选标题）已覆盖的作品不再补合成卡，
        # 否则同一部作品会出现「本地卡 + 看过卡」两张。
        watched_cards: list[dict] = []
        if source in ("all", "watched"):
            local_keys: set[str] = set()
            for card in [*cards, *season_cards]:
                for value in (card.get("title"), card.get("work_title"),
                              *card.get("_cover_titles", [])):
                    name = re.sub(r"\s+", "", str(value or "")).lower()
                    if name and len(name) >= 2:
                        local_keys.add(name)
            for card in self._watched_only_cards(match_state, keyword):
                title_key = re.sub(r"\s+", "", card["title"]).lower()
                if any(title_key in key or key in title_key for key in local_keys):
                    continue
                # 合成卡的 _cover_titles 支持模糊匹配；标题去重已足够，
                # 这里再过滤一次避免「花宵道中 / 花宵道中第二季」这类父子重复。
                watched_cards.append(card)
        cards = cards + watched_cards

        # 卡片标题（树分组 label）与抓取封面时用的标题可能不同：
        # 先用卡片标题，再退到该分组内文件的中文名 / 解析原名，命中就复用同一张封面。
        pending: list[tuple[str, list[str]]] = []
        for card in cards:
            if card.get("readonly"):
                # 合成卡：标题即封面候选，前端只渲染海报与名字
                pending.append((card["title"], [card["title"], *card.pop("_cover_titles", [])]))
                continue
            raw_label = card["title"]
            # 脏分组名（如 1.36G）展示也换成推断出的中文片名；封面仍先用
            # 原分组名匹配，避免已经缓存好的封面突然失效。
            if (not _CARD_CJK_RE.search(raw_label)
                    and _CARD_CJK_RE.search(card["search_keyword"])):
                card["title"] = card["search_keyword"]
            pending.append((card["title"], [raw_label, card["title"],
                                            *card.pop("_cover_titles")]))
        for card in season_cards:
            # 季卡片自己的标题（「作品 · 第 2 季」）必须排在最前：它带季标记，
            # 能命中本季单独设过的封面；排在作品名后面就永远被作品级封面抢先，
            # 用户给两季各设一张也会看着一模一样。
            pending.append((card["title"],
                            [card["title"], card["work_title"], *card.pop("_cover_titles")]))
        resolved = covers.resolve_cover_many(pending, cover_entries)

        # 合成卡的 with_cover / no_cover 过滤要在封面解析后做（本地卡已由 SQL 过滤）。
        if match_state in ("with_cover", "no_cover") and watched_cards:
            wanted = match_state == "with_cover"
            cards = [c for c in cards
                     if not c.get("readonly") or bool(resolved.get(c["title"])) == wanted]

        try:
            # 剧集墙默认合并本地作品 + 看过列表的合成卡，两者相加可能超过旧的 300
            # （真库约 228 本地组 + 130 看过条目 = 358），默认放宽到 600 避免合成卡
            # 被本地卡挤掉而看不到；仍受 opt.limit 约束。
            default_limit = 600 if source in ("all", "watched") else 300
            max_cards = max(1, min(int(opt.get("limit") or default_limit), 2000))
        except (TypeError, ValueError):
            max_cards = 300
        total = len(cards)
        cards = cards[:max_cards]
        season_total = len(season_cards)
        season_cards = season_cards[:max_cards]
        result = {
            "ok": True, "cards": cards, "total": total, "shown": len(cards),
            # 按季展开的卡片（P2-2）：前端「按季 / 按作品」切换用，默认展示 cards
            "season_cards": season_cards, "season_total": season_total,
            "covers": resolved,
            "cover_status": covers.status(),
        }
        _view_cache_put("wall", view_fp, result)
        return _cache_put(cache_key, result)

    # ---- 统计 / 日历 / 标签 / 多版本（P2-1 ~ P2-4） ------------------------
    def get_watch_stats(self, days: int = 30) -> dict:
        """观影报告：时长、完成率与每日趋势。

        **统计口径**（写进 FEATURES，改之前先想清楚）：

        - 优先用 ``watch_sessions.watched_ms``：只累加「连续播放」的位置增量，
          快进 / 拖进度条 / 回拖都不计入（P0-5 的口径）。
        - 该列是 v0.1.6 才加的，旧会话迁移后默认是 0。对 ``watched_ms=0`` 且
          确有播放区间的会话，读取时按区间做**保守估算**并标 ``estimated``，
          不写库、不冒充精确时长（详见 :func:`_session_ms_and_estimate`）。
        - 按会话的**开始日期**归日；跨零点的长会话整段算在开始那天。
        - 同一集看两遍算两次（真实发生过的观看），不做去重。
        - 黑名单里的作品不计入。
        """
        try:
            span = max(1, min(int(days or 30), 365))
        except (TypeError, ValueError):
            span = 30
        since = (datetime.now() - timedelta(days=span - 1)).strftime("%Y-%m-%d %H:%M:%S")
        rows = blacklist.filter_rows(
            db.rows(
                "SELECT s.started_at, COALESCE(s.watched_ms, 0) AS watched_ms, "
                "s.from_ms, s.to_ms, s.max_ms, s.file_id, "
                f"{_display_title_expr()} AS title, f.season_no, f.episode_no "
                "FROM watch_sessions s LEFT JOIN media_files f ON f.id = s.file_id "
                "WHERE COALESCE(s.started_at, '') >= ?",
                (since,),
            ),
            keys=("title",),
        )

        daily: dict[str, dict] = {}
        works: dict[str, dict] = {}
        total_ms = 0
        estimated_sessions = 0
        for row in rows:
            day = str(row.get("started_at") or "")[:10]
            ms, estimated = _session_ms_and_estimate(row)
            if estimated:
                estimated_sessions += 1
            total_ms += ms
            if day:
                bucket = daily.setdefault(day, {"date": day, "minutes": 0.0, "sessions": 0,
                                                "estimated": 0})
                bucket["minutes"] += ms / 60000
                bucket["sessions"] += 1
                bucket["estimated"] += int(estimated)
            title = str(row.get("title") or "").strip() or "（未关联文件）"
            work = works.setdefault(title, {"title": title, "minutes": 0.0, "sessions": 0,
                                            "files": set(), "last_at": "", "estimated": 0})
            work["minutes"] += ms / 60000
            work["sessions"] += 1
            work["estimated"] += int(estimated)
            if row.get("file_id"):
                work["files"].add(int(row["file_id"]))
            started = str(row.get("started_at") or "")
            if started > work["last_at"]:
                work["last_at"] = started

        series = []
        for offset in range(span - 1, -1, -1):
            day = (datetime.now() - timedelta(days=offset)).strftime("%Y-%m-%d")
            bucket = daily.get(day)
            series.append({"date": day,
                           "minutes": round(bucket["minutes"], 1) if bucket else 0.0,
                           "sessions": bucket["sessions"] if bucket else 0,
                           "estimated": bucket["estimated"] if bucket else 0})

        by_work = sorted(works.values(), key=lambda w: w["minutes"], reverse=True)[:20]
        for work in by_work:
            work["minutes"] = round(work["minutes"], 1)
            work["files"] = len(work["files"])

        active_days = sum(1 for d in series if d["minutes"] > 0)
        totals = {
            "minutes": round(total_ms / 60000, 1),
            "hours": round(total_ms / 3600000, 2),
            "sessions": len(rows),
            "active_days": active_days,
            "span_days": span,
            "avg_minutes_per_active_day": round(
                (total_ms / 60000) / active_days, 1) if active_days else 0.0,
            "works": len(works),
            "estimated_sessions": estimated_sessions,
        }
        progress = db.row(
            "SELECT COUNT(*) AS total, "
            "COALESCE(SUM(CASE WHEN completed = 1 THEN 1 ELSE 0 END), 0) AS done "
            "FROM watch_progress"
        ) or {}
        total_files = int(progress.get("total") or 0)
        done_files = int(progress.get("done") or 0)
        return {
            "ok": True,
            "days": span,
            "since": since,
            "daily": series,
            "by_work": by_work,
            "totals": totals,
            "completion": {
                "files": total_files,
                "completed": done_files,
                "rate": round(done_files / total_files * 100, 1) if total_files else 0.0,
            },
            "note": "优先按连续播放计（快进与拖进度条不计）；时长统计上线前的旧会话按播放区间保守估算，"
                    "标「估」与精确时长区分。同一集重看会累计。",
        }

    def get_continue_row(self, limit: int = 12) -> dict:
        """剧集墙顶部常驻的「继续观看」行：同一作品只留最新一条。"""
        try:
            size = max(1, min(int(limit or 12), 60))
        except (TypeError, ValueError):
            size = 12
        rows = blacklist.filter_rows(
            db.rows(
                "SELECT p.file_id, p.position_ms, p.percent, p.last_played_at, "
                f"{_display_title_expr()} AS display_title, f.title_guess, f.filename, "
                "f.season_no, f.episode_no "
                "FROM watch_progress p JOIN media_files f ON f.id = p.file_id "
                "WHERE p.completed = 0 AND p.position_ms > 0 AND p.dismissed_at IS NULL "
                "AND COALESCE(f.deleted_at, '') = '' "
                "ORDER BY p.last_played_at DESC",
            ),
            keys=("display_title", "filename", "title_guess"),
        )
        seen: set[str] = set()
        items: list[dict] = []
        for row in rows:
            title = str(row.get("display_title") or row.get("filename") or "").strip()
            if not title or title in seen:
                continue
            seen.add(title)
            items.append({
                "work_title": title,
                "file_id": row.get("file_id"),
                "filename": row.get("filename"),
                "season_no": row.get("season_no"),
                "episode_no": row.get("episode_no"),
                "percent": row.get("percent") or 0,
                "position_ms": row.get("position_ms") or 0,
                "last_played_at": row.get("last_played_at"),
            })
            if len(items) >= size:
                break
        # 看完一集但还有下一集：用下一集补位，点开直接从头播（不碰完成判定）。
        if len(items) < size:
            for extra in self._completed_followups(size, seen):
                items.append({
                    "work_title": extra["display_title"],
                    "file_id": extra["file_id"],
                    "filename": extra["filename"],
                    "season_no": extra["season_no"],
                    "episode_no": extra["episode_no"],
                    "percent": 0,
                    "position_ms": 0,
                    "last_played_at": extra["last_played_at"],
                    "after_completed": True,
                    "from_episode": extra["from_episode"],
                })
                if len(items) >= size:
                    break
        return {"ok": True, "items": items}

    def get_versions(self, file_id: int) -> dict:
        """同一 (作品, 季, 集) 的全部文件版本，供播放时下拉选择（P2-3）。

        「同作品」用中文名/猜测名 + 季 + 集判定，与展示层合并口径一致；
        不做任何删改，只是把同一集的多份文件列出来。
        """
        base = db.row(
            "SELECT id, COALESCE(NULLIF(TRIM(COALESCE(title_cn, title_guess)), ''), filename) AS title, "
            "season_no, episode_no FROM media_files WHERE id = ?",
            (int(file_id),),
        )
        if not base:
            return {"ok": False, "error": "文件不存在", "versions": []}
        if base["episode_no"] is None:
            return {"ok": True, "versions": [{"file_id": base["id"], "filename": "",
                                              "current": True}]}
        rows = db.rows(
            "SELECT f.id AS file_id, f.filename, f.path, f.size, f.deleted_at, "
            "COALESCE(p.percent, 0) AS percent, COALESCE(p.completed, 0) AS completed "
            "FROM media_files f LEFT JOIN watch_progress p ON p.file_id = f.id "
            "WHERE COALESCE(NULLIF(TRIM(COALESCE(f.title_cn, f.title_guess)), ''), f.filename) = ? "
            "AND COALESCE(f.season_no, 0) = COALESCE(?, 0) AND f.episode_no = ? "
            "ORDER BY COALESCE(f.size, 0) DESC, f.id",
            (base["title"], base["season_no"], base["episode_no"]),
        )
        for row in rows:
            row["current"] = int(row["file_id"]) == int(file_id)
        return {"ok": True, "versions": rows}

    def get_watch_calendar(self, month: str = "") -> dict:
        """观看日历：某个月每天看了多少分钟（P2-4）。不落表，按会话实时算。"""
        text = str(month or "").strip()
        if not re.fullmatch(r"\d{4}-\d{2}", text):
            text = datetime.now().strftime("%Y-%m")
        prefix = text + "-"
        rows = blacklist.filter_rows(
            db.rows(
                "SELECT s.started_at, COALESCE(s.watched_ms, 0) AS watched_ms, "
                "s.from_ms, s.to_ms, s.max_ms, "
                f"{_display_title_expr()} AS title "
                "FROM watch_sessions s LEFT JOIN media_files f ON f.id = s.file_id "
                "WHERE COALESCE(s.started_at, '') LIKE ?",
                (prefix + "%",),
            ),
            keys=("title",),
        )
        days: dict[str, dict] = {}
        titles: dict[str, Counter] = {}
        estimated_sessions = 0
        for row in rows:
            day = str(row.get("started_at") or "")[8:10]
            if not day:
                continue
            ms, estimated = _session_ms_and_estimate(row)
            if estimated:
                estimated_sessions += 1
            bucket = days.setdefault(day, {"day": day, "minutes": 0.0, "sessions": 0,
                                           "estimated": 0})
            bucket["minutes"] += ms / 60000
            bucket["sessions"] += 1
            bucket["estimated"] += int(estimated)
            titles.setdefault(day, Counter())[str(row.get("title") or "")] += 1
        out = []
        for day, bucket in sorted(days.items()):
            top = titles.get(day) or Counter()
            out.append({"day": day, "date": prefix + day,
                        "minutes": round(bucket["minutes"], 1),
                        "sessions": bucket["sessions"],
                        "estimated": bucket["estimated"],
                        "top_title": top.most_common(1)[0][0] if top else ""})
        return {"ok": True, "month": text, "days": out,
                "total_minutes": round(sum(d["minutes"] for d in out), 1),
                "estimated_sessions": estimated_sessions}

    def get_work_meta(self, work_keys: list | None = None) -> dict:
        """批量取作品标注（评分 / 标签），前端卡片一次取齐。"""
        keys = [str(k) for k in (work_keys or []) if str(k)]
        if not keys:
            return {"ok": True, "items": {}}
        marks = ",".join("?" for _ in keys)
        rows = db.rows(f"SELECT work_key, rating, tags, updated_at FROM work_meta "
                       f"WHERE work_key IN ({marks})", tuple(keys))
        return {"ok": True, "items": {r["work_key"]: r for r in rows}}

    def save_work_meta(self, work_key: str, rating=None, tags=None) -> dict:
        """保存作品评分 / 标签。``tags`` 传字符串（逗号分隔），空串即清空。"""
        key = str(work_key or "").strip()
        if not key:
            return {"ok": False, "error": "缺少作品标识"}
        try:
            score = None if rating in (None, "", "-") else int(rating)
        except (TypeError, ValueError):
            return {"ok": False, "error": "评分必须是 0~10 的整数"}
        if score is not None and not 0 <= score <= 10:
            return {"ok": False, "error": "评分必须在 0~10 之间"}
        text = ",".join(t.strip() for t in str(tags or "").replace("，", ",").split(",") if t.strip())
        db.execute(
            "INSERT INTO work_meta(work_key, rating, tags, updated_at) VALUES (?, ?, ?, ?) "
            "ON CONFLICT(work_key) DO UPDATE SET rating = excluded.rating, "
            "tags = excluded.tags, updated_at = excluded.updated_at",
            (key, score, text, db.now()),
        )
        return {"ok": True, "work_key": key, "rating": score, "tags": text}

    def preview_import(self, text: str) -> dict:
        """解析预览时就完成中文名自动匹配，结果直接展示，不留待办队列。"""
        return importer.preview(text or "")

    def commit_import(self, rows: list[dict], skip_unmatched: bool = False) -> dict:
        """确认导入。``skip_unmatched=True`` 时不导入未匹配中文名的行。"""
        return importer.commit(rows or [], skip_unmatched=bool(skip_unmatched))

    # ---- 外部清单导入（P1-2）：MAL XML / Bangumi Takeout JSON ---------------
    def read_import_file(self, path: str) -> dict:
        """读取清单文件内容（限制 20MB）。不解析，只把原文交给前端预览。"""
        return listimport.read_file(path)

    def choose_import_file(self) -> dict:
        try:
            import webview
            if not self._window:
                return {"ok": False, "error": "窗口尚未就绪，请直接粘贴路径"}
            result = self._window.create_file_dialog(
                webview.OPEN_DIALOG, allow_multiple=False,
                file_types=("清单文件 (*.xml;*.json;*.txt)", "所有文件 (*.*)"),
            )
            if result and len(result):
                return {"ok": True, "path": result[0]}
            return {"ok": False, "error": "已取消"}
        except Exception as exc:
            return {"ok": False, "error": f"对话框不可用，请直接粘贴路径（{exc}）"}

    def preview_import_file(self, filename: str = "", content: str = "") -> dict:
        """解析 MAL XML / Bangumi JSON 并返回预览 + 匹配结果 + 差异报告。"""
        return listimport.preview_file(filename or "", content or "")

    def commit_import_list(self, rows: list[dict], skip_unmatched: bool = False) -> dict:
        """按「只增不减 / 不降级 / 不覆盖手改」合并清单记录。"""
        return listimport.commit(rows or [], skip_unmatched=bool(skip_unmatched))

    def get_settings(self) -> dict:
        settings = db.all_settings()
        settings["db_path"] = str(config.DB_PATH)
        settings["autostart_enabled"] = autostart.is_enabled()
        settings["autostart_command"] = autostart.command()
        settings["potplayer_exists"] = Path(potplayer.potplayer_exe()).exists()
        settings["dictionary"] = metadata.stats()
        settings["obsidian"] = obsidian.status()
        # 远程 token 不回传明文：只告诉前端「是否已设置」，改动时用占位符保留原值。
        # （get_settings 也会经 PWA bridge 用，明文下发等于把服务口令送给任何调用方）
        token = str(settings.get("remote_token") or "")
        settings["remote_token"] = "********" if token else ""
        settings["remote_token_set"] = bool(token)
        return settings

    def save_settings(self, data: dict) -> dict:
        allowed = {
            "potplayer_path", "poll_interval_sec", "bluetooth_speaker_name",
            "complete_percent", "recording_enabled", "auto_sync_watched",
            # 完成判定四阈值（v0.1.6）：片头忽略秒数 / 最低续播百分比 / 片尾忽略百分比
            "min_resume_percent", "ignore_seconds_at_start", "ignore_percent_at_end",
            "http_proxy", "metadata_source", "bangumi_base", "window_width", "window_height",
            # 海报墙每行卡片数（0=自动 / 2~10=固定），越界值在写入前收敛
            "poster_columns",
            # 刮削限速与缓存（v0.1.6）：请求间隔 / 429 退避秒数 / 负缓存 TTL / 成功缓存天数
            "bangumi_rate_ms", "bangumi_backoff_sec", "online_negative_ttl_sec",
            "online_cache_ttl_days",
            # 列表展示标题偏好（P1-4）：cn 中文名优先 / orig 原名优先
            "title_lang_pref",
            "minimize_to_tray", "obsidian_folder", "obsidian_auto_sync",
            "everything_es_path", "everything_http_url", "everything_app_path",
            "everything_http_user", "everything_http_pass",
            "embed_player", "daemon_auto_start",
            # 视频黑名单：名称包含任一关键词 / 路径包含任一片段的视频默认隐藏，
            # 开关关闭后恢复全部
            "blacklist_enabled", "video_blacklist", "video_blacklist_paths",
            # 播放快捷键绑定与倍速步进：PotPlayer 各版本键位不同，允许在设置里改
            "pot_key_play_pause", "pot_key_stop", "pot_key_faster", "pot_key_slower",
            "pot_key_reset_speed", "pot_key_fullscreen", "pot_speed_step",
            # iPhone PWA 远程服务：仅桌面设置页可改，手机端 bridge 不暴露 save_settings
            "remote_port", "remote_bind", "remote_token",
        }
        for key, value in (data or {}).items():
            if key not in allowed:
                continue
            if key == "remote_token" and str(value) == "********":
                continue  # 前端回传的脱敏占位符：保留库里已存的真实 token
            if key == "remote_port":
                # 端口必须是 1~65535，非法值忽略，避免写出一个永远起不来的服务
                try:
                    port = int(str(value).strip())
                except (TypeError, ValueError):
                    continue
                if not (1 <= port <= 65535):
                    continue
                value = port
            if key == "obsidian_folder":
                try:
                    value = obsidian.safe_folder(str(value))
                except ValueError:
                    continue  # 非法路径直接忽略，sync 时也会二次拦截
            if key == "poster_columns":
                # 只允许 0（自动）或 2~10 列；非法值回退默认，防止把网格撑坏
                try:
                    n = int(str(value).strip())
                except (TypeError, ValueError):
                    n = 0
                value = n if (n == 0 or 2 <= n <= 10) else 0
            db.set_setting(key, value)
        if any(k in (data or {}) for k in (
                "http_proxy", "bangumi_base", "metadata_source",
                "bangumi_rate_ms", "bangumi_backoff_sec")):
            metadata.reset_online()  # 代理 / 策略 / 限速变了，刷新在线配置缓存与退避窗口
        if "autostart" in (data or {}):
            if data["autostart"] in (True, 1, "1", "true", "on"):
                autostart.enable()
            else:
                autostart.disable()
        # vault 路径允许指向尚不存在的新目录（用户换盘符 / 新建笔记库），但要建不出来
        # 必须把原因带回去，不能静默失败让设置页重开后又显示旧路径。
        settings_error = ""
        if "obsidian_vault" in (data or {}):
            vault_result = obsidian.set_options(
                vault=str(data["obsidian_vault"]).strip(), create=True)
            if not vault_result.get("ok"):
                settings_error = str(vault_result.get("error") or "Obsidian vault 路径保存失败")
        if "daemon_auto_start" in (data or {}):
            self._apply_daemon_auto_start()
        result = self.get_settings()
        if settings_error:
            result["settings_error"] = settings_error
        return result

    # ---------- Everything 快速检索 ----------
    def everything_capabilities(self) -> dict:
        return everything.capabilities()

    def everything_search(self, keyword: str, limit: int = 200) -> dict:
        result = everything.search(keyword, limit)
        rows = result.get("rows") if isinstance(result, dict) else None
        if rows:
            result["rows"] = blacklist.filter_rows(
                rows, keys=("name", "filename", "title", "display_title", "path")
            )
            result["hidden"] = len(rows) - len(result["rows"])
        return result

    def everything_open(self) -> dict:
        """打开本机 Everything 主程序（快捷方式）；路径由后端固定配置，前端不传参。"""
        return everything.open_app()

    # ---------- 网页搜索：抓 AGE / Seeduck 的搜索结果 ----------
    def web_search(self, keyword: str, limit: int = 0) -> dict:
        """把两个站点的搜索结果抓回来渲染成卡片；任一站点失败只影响它自己。"""
        return websearch.search(keyword or "", limit)

    def open_url(self, url: str) -> dict:
        """用系统默认浏览器打开链接。

        只放行 http/https：前端传来的字符串一律当不可信输入，
        禁止 ``file:`` / ``javascript:`` / ``ms-*`` 之类协议，
        也不拼 shell 命令（走 webbrowser 模块）。
        """
        text = str(url or "").strip()
        if not text:
            return {"ok": False, "error": "链接为空"}
        parsed = urllib.parse.urlsplit(text)
        if parsed.scheme not in ("http", "https"):
            return {"ok": False, "error": "只支持 http / https 链接"}
        if not parsed.netloc:
            return {"ok": False, "error": "链接缺少域名"}
        try:
            opened = webbrowser.open(text, new=2)
        except Exception as exc:
            return {"ok": False, "error": str(exc)}
        if not opened:
            return {"ok": False, "error": "没能唤起默认浏览器"}
        return {"ok": True, "url": text}


    # ---------- 追剧列表 ----------
    def watchlist_preview(self, text: str) -> dict:
        """导入前预览：按「已下载：/ 未下载：」分段统计，不写库。"""
        return watchlist.preview(text or "")

    def watchlist_import(self, text: str, replace: bool = False) -> dict:
        """导入清单；默认幂等追加，replace=True 由界面二次确认后清空重建。"""
        flag = replace in (True, 1, "1", "true", "on")
        return watchlist.import_text(text or "", replace=flag)

    def get_watchlist(self, keyword: str = "") -> dict:
        return watchlist.items(keyword or "")

    def watchlist_set_downloaded(self, item_id, downloaded: bool) -> dict:
        """未下载 ↔ 已下载；只改标记，不复制、不删除、不改顺序。"""
        return watchlist.set_downloaded(item_id, downloaded)

    def watchlist_move(self, item_id, delta: int) -> dict:
        """上移 / 下移一条，与同栏相邻条目交换顺序。"""
        return watchlist.move(item_id, int(delta))

    def watchlist_top(self, item_id) -> dict:
        """置顶：一下移到同栏最上面，不重排其它行、不跨栏、不改状态。"""
        return watchlist.move_top(item_id)

    def watchlist_add(self, title: str, downloaded: bool = False) -> dict:
        return watchlist.add(title, downloaded)

    def watchlist_rename(self, item_id, title: str) -> dict:
        return watchlist.rename(item_id, title)

    def watchlist_remove(self, item_id) -> dict:
        return watchlist.remove(item_id)

    # ---------- 动漫封面 ----------
    def cover_status(self) -> dict:
        return covers.status()

    def start_cover_fetch(self, limit: int = 0, force: bool = False) -> dict:
        """用户手动触发的一次性后台任务；不是定时任务，也不自动随启动运行。"""
        return covers.start_job(limit=limit, force=force)

    def cancel_cover_fetch(self) -> dict:
        return covers.cancel_job()

    def cover_data_uris(self, titles: list[str]) -> dict:
        """把已缓存的封面转成 data URI（WebView2 无法直接 file:// 读程序数据目录）。

        逐张限制大小，单张异常跳过；返回 {title: data:image/...;base64,...}。
        """
        import base64
        import mimetypes
        out: dict[str, str] = {}
        entries = covers.all_cover_entries()   # 一次查库 + 读随包资产索引，避免每张卡片一次 SQL
        # 封面索引只建一次：旧实现每张卡调 resolve_cover → 内部重算全部 subjects 的
        # 归一化键，400 张卡 = 400 次 O(封面条目) 重建，是首屏封面阶段的放大项。
        index = covers.cover_index(entries)
        for title in (titles or [])[:400]:
            name = covers.resolve_cover(str(title), entries, index=index)
            if not name:
                continue
            path = config.COVER_DIR / name
            try:
                stat = path.stat()
                if not path.is_file() or stat.st_size > 3 * 1024 * 1024:
                    continue
                stamp = (int(stat.st_mtime_ns), int(stat.st_size))
                cached = _COVER_URI_CACHE.get(name)
                if cached and cached[0] == stamp[0] and cached[1] == stamp[1]:
                    out[str(title)] = cached[2]
                    continue
                # 缩略图优先：卡片只显示约 150×200px，传原图会让 300+ 张卡的 base64
                # 累积到 180+ MB，跨进程塞进 WebView 后渲染线程解码卡死。
                # 生成失败（Pillow 不支持的格式 / 磁盘只读等）降级回原图，行为不变。
                uri = ""
                try:
                    uri = covers.thumb_data_uri(name, path)
                except Exception:
                    pass
                if not uri:
                    mime = mimetypes.guess_type(name)[0] or "image/jpeg"
                    encoded = base64.b64encode(path.read_bytes()).decode("ascii")
                    uri = f"data:{mime};base64,{encoded}"
                _COVER_URI_CACHE[name] = (stamp[0], stamp[1], uri)
                out[str(title)] = uri
            except Exception:
                continue
        return out

    def set_cover(self, title: str, image: str = "", src_type: str = "datauri") -> dict:
        """人工设定封面：支持粘贴的 base64 data URI / 本地图片路径 / 图片 URL。

        前端只传字符串，路径与 URL 都由后端读取/下载并校验魔数与大小，
        不信任任何前端内容；成功后写 subjects(source='manual')，自动抓取永不覆盖。
        """
        import base64
        text = str(title or "").strip()
        if not text:
            return {"ok": False, "error": "作品名为空"}
        payload = str(image or "").strip()
        kind = str(src_type or "datauri").lower()
        origin = f"manual:{kind}"
        try:
            if kind == "datauri":
                if not payload.startswith("data:image/") or ";base64," not in payload:
                    return {"ok": False, "error": "不是图片 data URI"}
                raw = payload.split(";base64,", 1)[1]
                data = base64.b64decode(raw, validate=True)
            elif kind == "path":
                p = Path(payload)
                exts = {".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp"}
                if not p.is_absolute() or p.suffix.lower() not in exts or not p.is_file():
                    return {"ok": False, "error": "本地图片路径无效"}
                if p.stat().st_size > 3 * 1024 * 1024:
                    return {"ok": False, "error": "图片超过 3 MB"}
                data = p.read_bytes()
                origin = f"manual:path:{p.name}"[:200]
            elif kind == "url":
                if not payload.startswith(("http://", "https://")):
                    return {"ok": False, "error": "图片地址必须是 http(s)"}
                resp = covers._get(payload, timeout=covers.IMAGE_TIMEOUT, retries=1)
                if resp.status_code != 200:
                    return {"ok": False, "error": f"下载失败 HTTP {resp.status_code}"}
                data = resp.content
                origin = f"manual:url:{payload}"[:200]
            else:
                return {"ok": False, "error": "不支持的图片来源"}
        except Exception as exc:
            return {"ok": False, "error": f"读取图片失败：{type(exc).__name__}"}
        result = covers.set_manual_cover(text, data, origin)
        if result.get("ok"):
            result["is_manual"] = True
        return result

    def clear_cover(self, title: str) -> dict:
        """撤销人工封面，恢复自动抓取。"""
        return covers.clear_manual_cover(title)

    def cover_is_manual(self, titles: list[str]) -> dict:
        """批量标记哪些作品用了人工封面，供剧集墙卡片显示角标。"""
        return {str(t): covers.is_manual(str(t)) for t in (titles or [])[:400]}

    def choose_image_file(self) -> dict:
        """系统文件对话框选一张本地图片；返回绝对路径，由 set_cover 读取。"""
        try:
            import webview
            if not self._window:
                return {"ok": False, "error": "窗口尚未就绪，请改用粘贴或图片地址"}
            result = self._window.create_file_dialog(
                webview.OPEN_DIALOG, allow_multiple=False,
                file_types=("图片文件 (*.jpg;*.jpeg;*.png;*.webp;*.gif;*.bmp)",),
            )
            if result and len(result):
                return {"ok": True, "path": str(result[0])}
            return {"ok": False, "error": "已取消"}
        except Exception as exc:
            return {"ok": False, "error": f"对话框不可用：{exc}"}

    # ---------- 后台进程管理 ----------
    def process_status(self) -> dict:
        """一次拿到守护 + 封面缓存 + PWA 远程服务状态，供「后台进程」页轮询。

        只读，不启动任何进程；封面抓取与远程服务启停仍是用户点按钮才发生。
        """
        daemon = self.daemon_running()
        return {
            "ok": True,
            "daemon": {
                "running": bool(daemon.get("running")),
                "pid": daemon.get("pid"),
                "auto_start": bool(self._daemon_auto_start_enabled()),
            },
            "covers": covers.status(),
            "cover_dir": str(config.COVER_DIR),
            "snapshot": snapshot.status(),
            "remote": self.remote_status(),
        }

    def snapshot_status(self) -> dict:
        """「后台进程」页展示最近一次封面积累的节点与时间（只读）。"""
        return snapshot.status()

    def export_snapshot(self) -> dict:
        """用户手动重新积累：写 Obsidian md + 图片，再打带时间戳的 tar.gz 包。

        不在启动时跑、不做定时任务；失败返回 ok=False 让前端提示，不抛异常打断页面。
        """
        try:
            return snapshot.export()
        except Exception as exc:
            return {"ok": False, "error": f"{type(exc).__name__}: {exc}"}

    def open_snapshot_notes(self) -> dict:
        """在资源管理器里打开积累目录（只打开目录，不碰用户笔记内容）。"""
        try:
            vault, notes_rel = snapshot.read_settings(None, None)
            root = vault.resolve()
            path = (root / notes_rel).resolve()
            path.relative_to(root)               # 防越界：只允许打开 vault 内的目录
            if not path.is_dir():
                return {"ok": False, "error": "积累目录还不存在，先点一次「立即重新积累」"}
            if not hasattr(os, "startfile"):
                return {"ok": False, "error": "当前系统不支持打开资源管理器"}
            os.startfile(str(path))              # 不是 shell 命令，无法被拼接注入
            return {"ok": True, "path": str(path)}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def get_directories(self) -> list[dict]:
        return scanner.list_directories()

    def add_directory(self, path: str) -> dict:
        result = scanner.add_directory(path or "")
        if result.get("ok"):
            self.scan_now()
        return result

    def remove_directory(self, dir_id: int) -> dict:
        return scanner.remove_directory(int(dir_id))

    # ---- 媒体库体检与路径重定位（P1-1）----------------------------------
    def diagnose_library(self) -> dict:
        """体检：目录是否可达、有多少文件找不到了。只读，不改任何数据。"""
        return scanner.diagnose_library()

    def preview_relocate(self, old_prefix: str, new_prefix: str) -> dict:
        """路径重定位预览：算出会改哪些行、有多少冲突，不写库。"""
        return scanner.preview_relocate(old_prefix, new_prefix)

    def apply_relocate(self, old_prefix: str, new_prefix: str) -> dict:
        """确认执行路径重定位：只 UPDATE 路径与缺失标记，不删除任何记录。

        播放进度、观看历史、看过的列表全部原样保留（主键不变）。
        缓存靠写库次数自动失效，无需手动清。
        """
        return scanner.apply_relocate(old_prefix, new_prefix)

    def dismiss_missing(self, file_ids: list | None = None) -> dict:
        """用户确认后隐藏「缺失」文件：软删（可恢复），不真删行、不动进度。"""
        return scanner.dismiss_missing(file_ids)

    # ---------- 集数待确认（v0.1.6，OPTIMIZATION #6 尾巴） ----------
    def get_episode_review(self, limit: int = 200) -> dict:
        """列出集数解析**低置信度**的文件，交给用户确认。

        只有 ``episode_confidence='low'`` 的才进来：解析器对这类写法（`[01]`、
        `01-02`）本身没有把握，静默猜一个不如让用户点一下。用户确认后
        ``episode_source`` 记为 ``user``，重新扫描不会再覆盖。
        """
        rows = db.rows(
            "SELECT f.id, f.filename, "
            f"{_display_title_expr()} AS display_title, f.season_no, f.episode_no, "
            "f.episode_source, f.path "
            "FROM media_files f "
            "WHERE f.episode_confidence = 'low' AND COALESCE(f.deleted_at, '') = '' "
            "ORDER BY f.filename COLLATE NOCASE LIMIT ?",
            (max(1, min(int(limit or 200), 1000)),),
        )
        return {"ok": True, "rows": blacklist.filter_rows(rows, keys=("display_title", "filename")),
                "total": len(rows)}

    def set_episode(self, file_id: int, season_no=None, episode_no=None) -> dict:
        """用户确认某文件的季/集，并把它标成 ``user`` 来源（重新扫描不再覆盖）。"""
        rec = db.row("SELECT id FROM media_files WHERE id = ?", (int(file_id),))
        if not rec:
            return {"ok": False, "error": "文件不存在"}
        try:
            season = None if season_no in (None, "", "-") else int(season_no)
            episode = None if episode_no in (None, "", "-") else int(episode_no)
        except (TypeError, ValueError):
            return {"ok": False, "error": "季 / 集必须是数字，留空表示不区季"}
        if season is not None and not 0 <= season <= 99:
            return {"ok": False, "error": "季数超出范围（0~99）"}
        if episode is not None and not 0 <= episode <= 9999:
            return {"ok": False, "error": "集数超出范围（0~9999）"}
        db.execute(
            "UPDATE media_files SET season_no = ?, episode_no = ?, episode_source = 'user', "
            "episode_confidence = 'high', updated_at = ? WHERE id = ?",
            (season, episode, db.now(), int(file_id)),
        )
        return {"ok": True, "file_id": int(file_id), "season_no": season, "episode_no": episode}

    def set_directory_enabled(self, dir_id: int, enabled: bool) -> dict:
        return scanner.set_directory_enabled(int(dir_id), bool(enabled))

    def choose_directory(self) -> dict:
        try:
            import webview
            if not self._window:
                return {"ok": False, "error": "窗口尚未就绪，请直接粘贴路径"}
            result = self._window.create_file_dialog(webview.FOLDER_DIALOG)
            if result and len(result):
                return {"ok": True, "path": result[0]}
            return {"ok": False, "error": "已取消"}
        except Exception as exc:
            return {"ok": False, "error": f"对话框不可用，请直接粘贴路径（{exc}）"}

    def scan_now(self) -> dict:
        def work():
            try:
                # scanner.scan() 内部已包含中文名自动匹配，结果当场入库
                self._last_scan = scanner.scan()
            except Exception as exc:
                self._last_scan = {"ok": False, "error": str(exc)}
        threading.Thread(target=work, name="mv-scan", daemon=True).start()
        return {"ok": True, "started": True}

    def get_last_scan(self) -> dict | None:
        return self._last_scan

    @staticmethod
    def _play_target(file_id: int, from_start: bool) -> tuple[str, int, str]:
        """解析播放目标：(路径, 断点毫秒, 展示标题)；不合法直接抛 ValueError。"""
        record = db.row("SELECT * FROM media_files WHERE id = ?", (int(file_id),))
        if not record:
            raise ValueError("找不到该文件记录")
        path = record["path"]
        if not Path(path).exists():
            if record["deleted_at"]:
                raise ValueError("本地文件已移入回收站；观看记录已保留，恢复文件后再播放")
            if record.get("missing_since"):
                raise ValueError(
                    "文件所在目录当前不可达（移动硬盘没插 / 网络盘掉线 / 盘符变了）。"
                    "观看进度已完整保留——插回硬盘后在设置页用「路径重定位」修正路径即可继续播放")
            raise ValueError("文件不在扫描库中或已被移动，请先扫描所在目录")
        position = 0
        if not from_start:
            progress = db.row("SELECT position_ms, completed FROM watch_progress WHERE file_id = ?", (record["id"],))
            if progress and not progress["completed"]:
                position = progress["position_ms"] or 0
        # 用户之前把这条从「继续观看」里移除过（软删）；重新点播放就让它回来
        db.execute(
            "UPDATE watch_progress SET dismissed_at = NULL WHERE file_id = ? AND dismissed_at IS NOT NULL",
            (record["id"],),
        )
        title = record["title_cn"] or record["title_guess"] or record["filename"]
        return path, position, title

    @staticmethod
    def _with_bluetooth(result: dict) -> dict:
        """播放成功时挂接蓝牙音箱保障结果，供前端决定是否提示。

        只在 ``ok`` 时探测：文件不存在 / PotPlayer 启动失败时不弹蓝牙提示。
        probe() 内部对未配置 / 无 pycaw / COM 异常一律静默，绝不影响播放结果。
        """
        if result.get("ok"):
            result["bluetooth"] = bluetooth.probe()
        return result

    def open_bluetooth_settings(self) -> dict:
        """前端「一键连接」按钮：打开 Windows 蓝牙设置页。"""
        return bluetooth.open_bluetooth_settings()

    # ---------- 外置字幕：扫描同目录 + 选为同名（PotPlayer 自动加载） ----------
    @staticmethod
    def _subtitle_video_path(file_id=None, path=None) -> Path:
        """把 file_id / path 解析成存在的视频路径，否则抛 ValueError。"""
        if path:
            p = Path(str(path).strip())
        else:
            row = db.row("SELECT path FROM media_files WHERE id = ?", (int(file_id),))
            if not row:
                raise ValueError("找不到该文件记录")
            p = Path(row["path"])
        if not p.is_file():
            raise ValueError("视频文件不存在或已被移动")
        return p

    def find_subtitles(self, file_id=None, path=None) -> dict:
        """列出视频同目录（含字幕子目录）的字幕候选，并标出当前生效的一条。

        PotPlayer 默认加载「与视频同名」的字幕，所以 active = 同名文件。
        字幕不入库，纯即时扫描；候选按匹配分排序。
        """
        try:
            video = self._subtitle_video_path(file_id, path)
        except (ValueError, TypeError) as exc:
            return {"ok": False, "error": str(exc)}
        best, cands = subtitles.best_for_video(video)
        active_name = f"{video.stem}"
        for c in cands:
            c["active"] = Path(c["path"]).stem == active_name
        return {"ok": True, "video": str(video), "active": best, "subtitles": cands}

    def select_subtitle(self, subtitle_path=None, file_id=None, path=None) -> dict:
        """把选中的字幕设为该视频的字幕：复制成「视频同名.<ext>」。

        只接受视频同目录（或字幕子目录）内的字幕文件，防止路径穿越；
        复制前把已有的同名字幕备份成 ``.bak``（可恢复），不碰视频文件本身。
        返回新字幕路径，前端据此带断点重新播放即可生效。
        """
        try:
            video = self._subtitle_video_path(file_id, path)
        except (ValueError, TypeError) as exc:
            return {"ok": False, "error": str(exc)}
        src = Path(str(subtitle_path or "").strip())
        if not src.is_file() or src.suffix.lower() not in config.SUBTITLE_EXTS:
            return {"ok": False, "error": "不是受支持的字幕文件"}
        # 安全：只允许视频所在目录及其字幕子目录里的文件
        allowed = {video.parent.resolve()}
        allowed.update((video.parent / d).resolve() for d in subtitles._SUB_DIRS if d)
        try:
            src_resolved = src.resolve()
        except OSError:
            return {"ok": False, "error": "字幕路径无效"}
        if src_resolved.parent not in allowed:
            return {"ok": False, "error": "字幕必须位于视频所在目录（或其字幕子目录）"}
        # 先清场：把视频所有「同名字幕」（各种扩展名）改为 .off，避免多个同名文件
        # 同时被 PotPlayer 加载（.ass 和 .srt 同名会让播放器叠加或随机选一个）。
        for ext in config.SUBTITLE_EXTS:
            existing = video.with_suffix(ext)
            if existing.is_file() and existing.resolve() != src_resolved:
                try:
                    existing.replace(existing.with_suffix(ext + ".off"))
                except OSError:
                    pass
        dst = video.with_suffix(src.suffix.lower())
        try:
            if src_resolved != dst.resolve():
                shutil.copy2(src_resolved, dst)
        except OSError as exc:
            return {"ok": False, "error": f"设置字幕失败：{exc}"}
        return {"ok": True, "subtitle": str(dst), "name": dst.name}

    def clear_subtitle(self, file_id=None, path=None) -> dict:
        """关闭字幕：把同名外置字幕改名为 ``.off``（可逆），重新播放即无字幕。"""
        try:
            video = self._subtitle_video_path(file_id, path)
        except (ValueError, TypeError) as exc:
            return {"ok": False, "error": str(exc)}
        changed = []
        for ext in config.SUBTITLE_EXTS:
            f = video.with_suffix(ext)
            if f.is_file():
                try:
                    f.replace(f.with_suffix(ext + ".off"))
                    changed.append(f.name)
                except OSError:
                    pass
        return {"ok": True, "cleared": changed}

    def play_file(self, file_id: int, from_start: bool = False) -> dict:
        try:
            path, position, _title = self._play_target(file_id, from_start)
        except ValueError as exc:
            return {"ok": False, "error": str(exc)}
        result = potplayer.play(path, position)
        if result.get("ok"):
            result["position_ms"] = position
        return self._with_bluetooth(result)

    def play_external(self, path: str) -> dict:
        """播放一个不在扫描库里的本地文件（Everything 全盘检索结果用）。"""
        p = Path(str(path or "").strip())
        if not p.is_file():
            return {"ok": False, "error": "文件不存在或已被移动"}
        if p.suffix.lower() not in config.VIDEO_EXTS:
            return {"ok": False, "error": "不是受支持的视频文件"}
        return self._with_bluetooth(potplayer.play(str(p), 0))

    # ---------- 播放控制（保留 PotPlayer：WM_COMMAND 指令 + 命令行换片） ----------
    PLAYER_ACTIONS = ("play_pause", "play", "pause", "stop", "fullscreen")

    def player_control(self, action: str) -> dict:
        """播放/暂停、停止、全屏：白名单动作才允许下发，防止前端传任意命令码。

        播放类动作走 PotPlayer 的 WM_COMMAND 指令并复查状态（会返回实际生效的那条路径），
        全屏没有对应命令码，仍然用快捷键通道。
        """
        action = str(action or "").strip()
        if action not in self.PLAYER_ACTIONS:
            return {"ok": False, "error": f"不支持的播放控制：{action}"}
        if action == "fullscreen":
            return potplayer.send_key("fullscreen")
        return potplayer.control(action)


    def player_speed(self, target: float) -> dict:
        try:
            value = float(target)
        except (TypeError, ValueError):
            return {"ok": False, "error": "倍速必须是数字"}
        if value not in potplayer.SPEED_PRESETS:
            return {"ok": False, "error": "只支持 1.0 / 1.25 / 1.5 / 2.0 倍速"}
        return potplayer.apply_speed(value)

    def player_fast_forward(self, seconds: float = 85) -> dict:
        """一键快进固定秒数（默认 85 秒 = 1 分 25 秒）。

        PotPlayer 方向键的快进步进不固定、还会被用户自定义键位改掉，做不了精确
        85 秒；这里读当前位置后用 POT_SET_CURRENT_TIME 直接设绝对毫秒位置，一次
        到位。播放器未运行 / 已到片尾 / 跳转失败都如实返回，绝不假装成功。
        """
        try:
            delta_s = float(seconds)
        except (TypeError, ValueError):
            return {"ok": False, "error": "快进秒数必须是数字"}
        if not 1 <= delta_s <= 3600:
            return {"ok": False, "error": "快进秒数只能在 1~3600 之间"}
        status = potplayer.read_status()
        if not status.get("available"):
            return {"ok": False, "error": status.get("reason") or "PotPlayer 未运行"}
        delta_ms = int(round(delta_s * 1000))
        position_ms = int(status.get("position_ms") or 0)
        duration_ms = int(status.get("duration_ms") or 0)
        target_ms = position_ms + delta_ms
        if duration_ms > 0:                       # 0 表示时长未知，不设上限
            target_ms = min(target_ms, duration_ms)
        if target_ms <= position_ms:
            return {"ok": True, "position_ms": position_ms, "target_ms": position_ms,
                    "delta_ms": 0, "at_end": True}
        if not potplayer.seek_current(target_ms):
            return {"ok": False, "error": "跳转失败：找不到播放器窗口",
                    "position_ms": position_ms}
        return {"ok": True, "position_ms": position_ms, "target_ms": target_ms,
                "delta_ms": target_ms - position_ms, "at_end": False}

    def player_bindings(self) -> dict:
        """设置页读取当前键位与步进（不暴露任意配置，只读播放控制相关项）。"""
        return {
            "ok": True,
            "keys": {name: potplayer.binding(name) for name in potplayer.DEFAULT_KEY_BINDINGS},
            "step": potplayer.speed_step(),
            "presets": list(potplayer.SPEED_PRESETS),
            "steps": list(potplayer.SPEED_STEPS),
            "key_choices": sorted(potplayer.VK_CODES),
        }

    def player_adjacent(self, file_id: int, direction: str = "next") -> dict:
        """按「作品 → 季 → 集」找上一集/下一集；只返回目标，播放仍由前端统一发起。

        复用 get_media_tree 的分组结果，保证与媒体库/剧集墙看到的是同一套顺序。
        """
        try:
            fid = int(file_id)
        except (TypeError, ValueError):
            return {"ok": False, "error": "文件 id 无效"}
        return self._adjacent_in_tree(self.get_media_tree({"mode": "series"}), fid, direction)

    def _adjacent_in_tree(self, tree: dict, fid: int, direction: str = "next") -> dict:
        """在已构建好的剧集树里求相邻集，供 player_adjacent 与继续观看补集共用。

        补集一次要处理多部作品，共用同一棵树可避免反复重建分组。
        """
        step = -1 if str(direction) == "prev" else 1
        for group in tree.get("groups", []):
            files: list[dict] = []

            def walk(node: dict) -> None:
                files.extend(node.get("files") or [])
                for child in node.get("children") or []:
                    walk(child)

            walk(group)
            if not any(int(f.get("id") or 0) == fid for f in files):
                continue
            ordered = sorted(files, key=library_tree._file_order)
            ids = [int(f["id"]) for f in ordered if f.get("id") is not None]
            if fid not in ids:
                return {"ok": False, "error": "该文件不在剧集序列中"}
            index = ids.index(fid) + step
            if index < 0 or index >= len(ids):
                return {"ok": False, "error": "已经是第一集" if step < 0 else "已经是最后一集"}
            target = ordered[index]
            src_index = index - step
            src_item = ordered[src_index] if 0 <= src_index < len(ordered) else None
            return {
                "ok": True, "file_id": ids[index],
                "title": target.get("display_title") or target.get("title_guess") or target.get("filename"),
                "direction": "next" if step > 0 else "prev",
                "index": index + 1, "total": len(ids),
                # 树里算出的季/集（可能与 DB 原始 null 不同）。取数侧据此判断
                # 「下一集」是不是无集号的特典/PV/剧场版，避免显示成「第 0 集」。
                "season": target.get("tree_season"), "episode": target.get("tree_episode"),
                "from_season": src_item.get("tree_season") if src_item else None,
                "from_episode": src_item.get("tree_episode") if src_item else None,
            }
        return {"ok": False, "error": "找不到该文件所属的剧集分组"}

    # ---------- 软件内嵌播放（失败自动降级为外部播放） ----------
    def embed_status(self) -> dict:
        state = embedded_player.status()
        state["enabled"] = bool(db.get_int("embed_player", config.DEFAULTS["embed_player"]))
        return state

    def set_embed_player(self, enabled: bool) -> dict:
        wanted = 1 if enabled in (True, 1, "1", "true", "on") else 0
        db.set_setting("embed_player", wanted)
        return {"ok": True, "enabled": bool(wanted)}

    def play_embedded(self, file_id: int, from_start: bool = False, rect: dict | None = None) -> dict:
        try:
            path, position, title = self._play_target(file_id, from_start)
        except ValueError as exc:
            return {"ok": False, "error": str(exc)}
        result = embedded_player.play(path, position, rect)
        if result.get("ok"):
            result["title"] = title
        return self._with_bluetooth(result)

    def play_embedded_path(self, path: str, rect: dict | None = None) -> dict:
        """全盘快搜结果（不在扫描库）也走软件内播放。"""
        p = Path(str(path or "").strip())
        if not p.is_file():
            return {"ok": False, "error": "文件不存在或已被移动"}
        if p.suffix.lower() not in config.VIDEO_EXTS:
            return {"ok": False, "error": "不是受支持的视频文件"}
        result = embedded_player.play(str(p), 0, rect)
        if result.get("ok"):
            result["title"] = p.name
        return self._with_bluetooth(result)

    def embed_sync(self, rect: dict | None = None) -> dict:
        return embedded_player.sync(embedded_player.rect_from_css(rect))

    def embed_stop(self) -> dict:
        return embedded_player.detach()

    def open_data_folder(self) -> dict:
        config.ensure_dirs()
        try:
            os.startfile(str(config.DATA_DIR))
            return {"ok": True}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    @staticmethod
    def _daemon_processes() -> list:
        """列出托盘守护进程。

        源码版命令行是 ``pythonw.exe daemon.py``；打包版是同一个 exe 带
        ``--daemon``。打包版必须靠这个参数区分，否则会把主窗口也算成守护。

        判定必须精确到「可执行文件是 python/pythonw，且某个参数的路径名恰好是
        daemon.py」：早期用整条命令行做子串匹配，会把 ``python -c "…daemon.py…"``
        这类诊断脚本、CLI 命令误判成守护，让状态显示与实际不符。

        每个进程单独容错：单个进程无权限 / 已退出只跳过它，绝不中断整轮扫描
        （否则排在守护之前的系统进程一抛异常，就会漏报成「守护未启动」）。
        psutil 整体枚举失败时静默降级为空列表。
        """
        found = []
        try:
            own_exe = str(runtime.executable()).replace("\\", "/").lower()
            own_exe_name = own_exe.rsplit("/", 1)[-1]
            # 打包版守护的可执行文件名固定是产品 exe，与「自己这份 exe 的完整路径」
            # 无关：源码版主窗口 + 打包版守护混用时（先用 exe，后来又跑 run.py）路径
            # 必然不同，只认自己的路径会漏报成「未启动」；用户点「启动」又被守护
            # 互斥体挡回来，于是永远开不起来。守护写的是同一个数据目录，名字 +
            # --daemon 对上即可。
            packaged_names = {own_exe_name, _PRODUCT_EXE_NAME} - {"python.exe", "pythonw.exe"}
            for proc in psutil.process_iter(["cmdline"]):
                try:
                    parts = proc.info.get("cmdline") or []
                    if not parts:
                        continue
                    first = str(parts[0]).replace("\\", "/").lower()
                    exe_name = first.rsplit("/", 1)[-1]
                    is_python = exe_name in ("python.exe", "pythonw.exe")
                    # 参数里存在路径末段恰好为 daemon.py 的脚本才算源码版守护
                    script_arg = any(
                        str(part).replace("\\", "/").rsplit("/", 1)[-1].lower() == "daemon.py"
                        for part in parts[1:]
                    )
                    source_mode = is_python and script_arg
                    packaged_mode = exe_name in packaged_names and "--daemon" in parts
                    if source_mode or packaged_mode:
                        found.append(proc)
                except Exception:
                    continue
        except Exception:
            pass
        return found

    def daemon_running(self) -> dict:
        """检查托盘守护进程是否已经在运行（避免重复拉起多个托盘图标）。"""
        procs = self._daemon_processes()
        if procs:
            return {"running": True, "pid": procs[0].pid}
        return {"running": False}

    def start_daemon(self) -> dict:
        state = self.daemon_running()
        if state["running"]:
            return {"ok": True, "already": True}
        try:
            subprocess.Popen(
                runtime.daemon_command(),
                cwd=str(config.APP_DIR), close_fds=True,
            )
            return {"ok": True}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def stop_daemon(self) -> dict:
        """停止当前托盘守护进程（设置里关掉自动启动时立即生效）。

        先优雅 terminate，超时再 kill；单个进程异常不影响其余进程，也绝不抛到前端。
        """
        stopped = 0
        for proc in self._daemon_processes():
            try:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except Exception:
                    proc.kill()
                stopped += 1
            except Exception:
                continue
        self._daemon_auto_started = False
        return {"ok": True, "stopped": stopped}

    @staticmethod
    def _daemon_auto_start_enabled() -> bool:
        return db.get_int("daemon_auto_start", config.DEFAULTS["daemon_auto_start"]) == 1

    def ensure_daemon_auto_start(self) -> dict:
        """窗口就绪后调用：默认自动拉起后台记录，设置里关闭后什么也不做。

        刻意不放在 ``Api.__init__``——单测会大量实例化 Api，绝不能在那里
        真的拉起进程。这里只被 create_window() / 前端 init() 显式调用。
        """
        if not self._daemon_auto_start_enabled():
            return {"ok": True, "started": False, "disabled": True}
        if self._daemon_auto_started or self.daemon_running()["running"]:
            return {"ok": True, "started": False, "already": True}
        result = self.start_daemon()
        if result.get("ok") and not result.get("already"):
            self._daemon_auto_started = True
        return {
            "ok": bool(result.get("ok")),
            "started": bool(result.get("ok")),
            "error": result.get("error", ""),
        }

    def _apply_daemon_auto_start(self) -> dict:
        """设置页保存后立刻生效：开 -> 马上补拉起，关 -> 停掉当前守护。"""
        self._daemon_auto_started = False
        if self._daemon_auto_start_enabled():
            return self.start_daemon()
        return self.stop_daemon()

    # ---------- iPhone PWA 远程服务（后台进程页启停） ----------
    @staticmethod
    def _remote_processes() -> list:
        """列出 PWA 远程服务进程。

        与守护同源的「cmdline 精确特征匹配」：源码版必须是 python/pythonw 且
        带 ``-m app.remote_server``；打包版是产品 exe 且带 ``--remote-server``。
        刻意不保存 Popen 句柄——跨 Api 实例 / 窗口重启后仍能管理外部手工启动的
        进程；也不用「端口被占」判定（会被别的程序占用导致误杀）。
        """
        found = []
        try:
            own_exe = str(runtime.executable()).replace("\\", "/").lower()
            own_exe_name = own_exe.rsplit("/", 1)[-1]
            packaged_names = {own_exe_name, _PRODUCT_EXE_NAME} - {"python.exe", "pythonw.exe"}
            for proc in psutil.process_iter(["cmdline"]):
                try:
                    parts = proc.info.get("cmdline") or []
                    if not parts:
                        continue
                    first = str(parts[0]).replace("\\", "/").lower()
                    exe_name = first.rsplit("/", 1)[-1]
                    is_python = exe_name in ("python.exe", "pythonw.exe")
                    # 源码版：参数里恰好出现相邻的两个元素 -m / app.remote_server
                    source_mode = False
                    if is_python:
                        low = [str(p).lower() for p in parts[1:]]
                        for i in range(len(low) - 1):
                            if low[i] == "-m" and low[i + 1] == "app.remote_server":
                                source_mode = True
                                break
                    packaged_mode = exe_name in packaged_names and "--remote-server" in parts
                    if source_mode or packaged_mode:
                        found.append(proc)
                except Exception:
                    continue
        except Exception:
            pass
        return found

    def remote_status(self) -> dict:
        """PWA 远程服务状态（只读）：进程存活 + 端口监听，供后台进程页展示。"""
        procs = self._remote_processes()
        port = db.get_int("remote_port", config.DEFAULTS["remote_port"])
        bind = str(db.get_setting("remote_bind", config.DEFAULTS["remote_bind"]) or "")
        token = str(db.get_setting("remote_token") or "")
        listening = False
        # 只把「进程活着」作为运行判据；端口探测仅用于提示端口是否被别的程序占用。
        # 按绑定地址选探测目标：IPv4 通配/具体 IP 连 127.0.0.1；IPv6-only 必须连
        # ::1 或具体 IPv6，否则会误判「端口未监听」。绑定 :: 双栈时 IPv4 也能连，
        # 但显式用 ::1 更贴合其 IPv6 语义。失败不影响「进程活着」这个主判据。
        if procs:
            if ":" in bind:
                probe_host = "::1" if bind == "::" else bind.strip("[]")
            else:
                probe_host = "127.0.0.1"
            try:
                with socket.create_connection((probe_host, port), timeout=0.4):
                    listening = True
            except OSError:
                pass
        return {
            "ok": True,
            "running": bool(procs),
            "pid": procs[0].pid if procs else None,
            "listening": listening,
            "port": port,
            "bind": bind,
            "token_set": bool(token),
        }

    def start_remote(self) -> dict:
        """启动 iPhone PWA 远程服务：独立进程，不随主窗口自动启动。"""
        state = self.remote_status()
        if state["running"]:
            return {"ok": True, "already": True, "pid": state["pid"]}
        if not state["token_set"]:
            return {"ok": False, "error": "请先在「后台进程」页设置访问口令再启动"}
        try:
            # 不保存 Popen：状态与停止都靠 cmdline 扫描，跨实例一致。
            subprocess.Popen(
                runtime.remote_command(),
                cwd=str(config.APP_DIR), close_fds=True,
            )
            return {"ok": True}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def stop_remote(self) -> dict:
        """停止 PWA 远程服务：只杀按精确特征识别到的自己的进程，逐个容错。"""
        stopped = 0
        for proc in self._remote_processes():
            try:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except Exception:
                    proc.kill()
                stopped += 1
            except Exception:
                continue
        return {"ok": True, "stopped": stopped}

    def dictionary_status(self) -> dict:
        return metadata.stats()

    def rematch_all(self, force: bool = False) -> dict:
        """手动重新匹配所有未识别标题（改了代理或补了词典后可点）。

        ``force=True`` 即「强制重刮」：清空刮削缓存后重查，但仍保护用户手改
        （``match_by='user'`` 的标题不会被覆盖）。
        """
        result = metadata.rematch_all(force=bool(force))
        return {k: v for k, v in result.items() if k != "results"}

    def clear_scrape_cache(self) -> dict:
        """只清缓存、不立即重刮（用户想省流量时用）。"""
        result = metadata.clear_scrape_cache()
        result["stats"] = metadata.scrape_cache_stats()
        return result

    def scrape_cache_stats(self) -> dict:
        return metadata.scrape_cache_stats()

    def import_alias_file(self) -> dict:
        """可选：手动批量补充 data/alias_import.json 后导入。"""
        return metadata.import_alias_file()

    # ---- Obsidian 知识沉淀 -------------------------------------------------
    def obsidian_status(self) -> dict:
        return obsidian.status()

    def obsidian_sync(self, note: str = "") -> dict:
        """手动同步：把开发流程、自测结果、路线图写进 vault 的独立命名空间。"""
        return obsidian.sync(reason="界面手动同步", kind="manual", note=note or "")

    def obsidian_set_vault(self, path: str) -> dict:
        return obsidian.set_options(vault=path)

    def obsidian_open_folder(self) -> dict:
        return obsidian.open_notes_folder()


# Rust 迁移阶段 6：可回滚代理钩子。默认（未设 MAGIC_RS_SERVICE）patch 是 no-op，
# 生产零影响；MAGIC_RS_SERVICE=1 且 magic_service.pyd 存在时，把 5 个只读方法
# （get_versions/get_stats/get_history/get_watch_stats/get_watch_calendar/
# get_work_meta/get_episode_review/get_watched_list/get_directories/
# scrape_cache_stats/get_media_files/get_completed/get_continue_watching）替换为 Rust 版。
# 后两者仅主体 SQL + blacklist 过滤走 Rust，树依赖 helper 保留 Python。
# 方法体本身不动，删除环境变量即秒级回滚。
from . import api_service_rs as _api_service_rs  # noqa: E402

_api_service_rs.patch(Api)
