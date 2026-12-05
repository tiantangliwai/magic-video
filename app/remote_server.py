"""iPhone PWA 远程服务层：把现有 :class:`app.api.Api` 包装成 HTTP 服务。

设计契约（见 docs/IPHONE_REMOTE_ACCESS_ASSESSMENT.md §5.3 / §5.6）：

- **独立进程**：不由主窗口 / 守护自动拉起，用户显式运行 ``python -m app.remote_server``。
  无头实例化 ``Api()``（只建库 + 词典，不碰 pywebview / 守护 / 播放器）。
- **默认不暴露公网**：绑定地址默认 ``127.0.0.1``；手机访问需用户显式改成内网 IP
  或 ``0.0.0.0``，并通过蒲公英等组网隧道进入。
- **认证**：除页面外壳与静态资源外，所有 API / 视频 / 封面请求都要 token。
  token 从 ``X-Magic-Token`` 头或 ``?token=`` 查询参数取，用 ``hmac.compare_digest`` 比较。
- **方法白名单**：只暴露纯数据 / 纯业务方法；窗口、对话框、原生播放器、进程启停、
  联网搜索一律拒绝。脱敏 ``get_app_info`` / ``get_settings``，绝不回传本机路径与 token。
- **视频 Range 流**：``/video/<id>`` 按 file_id 查 ``media_files.path``，做路径白名单
  （``file_ops.is_safe_video_path`` + ``directories.enabled=1`` 根目录）后返回 206。
- **进度上报**：``/api/report_progress`` 复刻守护的 IMMEDIATE 事务与防回退 / 完成清 0
  语义，避免手机与 PotPlayer 双端互相覆盖断点。

只用 Python 标准库，不引入任何第三方 HTTP 依赖（项目惯例：零第三方网络栈）。
"""
from __future__ import annotations

import argparse
import hmac
import json
import mimetypes
import os
import re
import socket
import sys
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable
from urllib.parse import parse_qs, unquote, urlsplit

from . import config, db, file_ops, subtitles, transcoder

# 方法白名单（名字必须精确存在于 Api 上）。分只读与写两类，便于审计。
# 只列「不涉及窗口 / 原生 / 网络 / 进程」的方法。
READ_METHODS: frozenset[str] = frozenset({
    "get_app_info", "get_stats", "get_versions", "get_work_meta",
    "get_continue_watching", "get_completed", "get_history", "get_watched_list",
    "get_media_files", "get_media_files_page", "get_media_tree", "get_poster_wall",
    "get_directories", "get_watchlist", "watchlist_preview", "get_last_scan",
    "get_watch_stats", "get_watch_calendar", "get_continue_row",
    "cover_data_uris", "cover_status", "cover_is_manual",
    "get_settings", "everything_capabilities", "process_status", "snapshot_status",
    "find_subtitles", "get_episode_review",
})

WRITE_METHODS: frozenset[str] = frozenset({
    "update_watched", "rename_work", "set_watched_season", "set_episode",
    "mark_watched", "mark_unwatched", "reset_progress", "batch_mark",
    "dismiss_continue_watching", "delete_history_session",
    "delete_watched", "clean_watched_list", "sync_watched_from_history",
    "sync_watched_auto", "watchlist_move", "watchlist_top",
    "watchlist_set_downloaded", "watchlist_import", "watchlist_add",
    "watchlist_rename", "watchlist_remove", "save_work_meta",
    "clear_cover",  # set_cover 走 datauri，体积大且是写盘，PWA 首版不开
    "set_theme",
})

ALLOWED_METHODS: frozenset[str] = READ_METHODS | WRITE_METHODS

# 前端 PWA 外壳与静态资源：无需 token（便于 Safari「添加到主屏幕」直接打开）。
# 这些文件不含任何本机数据，敏感数据全走带 token 的 /api/bridge。
PUBLIC_PATHS: frozenset[str] = frozenset({
    "/", "/index.html", "/app.js", "/style.css", "/manifest.webmanifest",
    "/pwa.js", "/pwa.css", "/player.html", "/sw.js", "/icon-192.png", "/icon-512.png",
})

_TOKEN_RE = re.compile(r"^[0-9a-f]{20}\.jpg$", re.IGNORECASE)


def is_ipv6_host(host: str) -> bool:
    """绑定地址是否为 IPv6（含冒号即视为 IPv6；``::`` / ``::1`` / 具体地址都算）。

    不解析具体合法性（交给 socket 层报错），只用于选 AF_INET6 与 URL 加括号。
    """
    return ":" in str(host or "")


def format_host_for_url(host: str) -> str:
    """把绑定地址转成 URL 里的 host 片段：IPv6 必须用方括号包住。

    ``::`` -> ``[::]``；``0.0.0.0`` / ``127.0.0.1`` 原样返回。前端展示与
    启动日志共用这套规则，避免 IPv6 地址里的冒号被当成端口分隔符。
    """
    text = str(host or "")
    if is_ipv6_host(text) and not text.startswith("["):
        return f"[{text}]"
    return text


def access_url(host: str, port: int, suffix: str = "/") -> str:
    """拼出可直接在浏览器打开的 URL（IPv6 已加方括号）。"""
    return f"http://{format_host_for_url(host)}:{port}{suffix}"

# Safari 常发 Range: bytes=0-（无上界）。若照单全收会把整个 2GB 文件塞进一次响应：
# 用户一暂停，Safari 停止读 socket，服务线程就卡在 wfile.write()，恢复播放的请求
# 在同一 keep-alive 连接上排队 —— 表现就是「暂停后卡住不动」。
# 封顶单片后每次响应最多写这么点，缓冲区很快排空，连接能继续处理下一个 Range。
MAX_RANGE_BYTES = 2 * 1024 * 1024


class RemoteConfig:
    """服务的运行时依赖（API 实例 + token + 静态目录），显式注入便于测试。"""

    def __init__(self, api: Any | None = None, token: str = "",
                 web_dir: Path | None = None):
        from .api import Api  # 延迟导入：避免模块 import 期触发 db.init_db()
        self.api = api if api is not None else Api()
        self.token = str(token or "")
        self.web_dir = Path(web_dir or config.WEB_DIR)

    def authorized(self, token: str) -> bool:
        # 未设置 token 时：本机内网端口 + 组网隧道才进得来，服务本身仍拒绝匿名 API。
        if not self.token:
            return False
        return hmac.compare_digest(str(token or ""), self.token)


def _json_bytes(payload: Any) -> bytes:
    return json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def sanitize_app_info(info: dict) -> dict:
    """只保留手机端确实会用的字段，去掉本机路径与运行时信息。"""
    return {
        "version": str(info.get("version") or ""),
        "theme": str(info.get("theme") or "light"),
        "poster_columns": int(info.get("poster_columns") or 0),
    }


def call_api(remote: RemoteConfig, name: str, args: list[Any]) -> dict:
    """白名单校验 + 反射调用。任何异常都转成 JSON 错误，不让服务抛栈。"""
    if name not in ALLOWED_METHODS:
        return {"ok": False, "error": f"方法未授权或不存在：{name}"}
    fn: Callable[..., Any] | None = getattr(remote.api, name, None)
    if not callable(fn):
        return {"ok": False, "error": f"方法未实现：{name}"}
    try:
        result = fn(*(args or []))
        if name == "get_app_info" and isinstance(result, dict):
            result = sanitize_app_info(result)
        elif name == "get_settings" and isinstance(result, dict):
            # 二次兜底：即便 Api 端忘了脱敏，也不能把 db_path / token 送出去
            for key in ("db_path", "autostart_command", "app_dir", "potplayer",
                        "python", "remote_token"):
                result.pop(key, None)
        return {"ok": True, "result": result}
    except TypeError as exc:
        return {"ok": False, "error": f"参数不匹配：{exc}"}
    except Exception as exc:  # noqa: BLE001 - HTTP 边界必须兜住一切
        return {"ok": False, "error": f"调用失败：{exc}"}


def _enabled_roots() -> list[Path]:
    rows = db.rows("SELECT path FROM directories WHERE enabled = 1")
    return [Path(r["path"]) for r in rows if str(r.get("path") or "").strip()]


def resolve_video_path(file_id: int) -> tuple[Path | None, str]:
    """file_id → 受白名单保护的绝对路径。返回 (path, error)。"""
    try:
        fid = int(file_id)
    except (TypeError, ValueError):
        return None, "文件 id 非法"
    if fid <= 0:
        return None, "文件 id 非法"
    row = db.row("SELECT path, filename FROM media_files WHERE id = ? AND deleted_at IS NULL", (fid,))
    if not row:
        return None, "文件不存在"
    raw = str(row.get("path") or "")
    ok, why = file_ops.is_safe_video_path(raw)
    if not ok:
        return None, why
    target = Path(raw)
    try:
        resolved = target.resolve(strict=False)
    except OSError as exc:
        return None, f"路径不可解析：{exc}"
    # 必须落在已登记的扫描根目录内，防目录穿越读任意文件
    if not any(resolved == root.resolve(strict=False) or resolved.is_relative_to(root.resolve(strict=False))
               for root in _enabled_roots()):
        return None, "文件不在已添加的扫描目录内"
    if not resolved.is_file():
        return None, "文件不存在或已被移动"
    return resolved, ""


def report_progress(file_id: int, position_ms: int, duration_ms: int,
                    completed: bool) -> dict:
    """手机端进度上报：复刻守护 watcher 的写库语义，避免双端打架。

    关键约束（docs/IPHONE_REMOTE_ACCESS_ASSESSMENT.md §5.3 第 4 点）：
    - IMMEDIATE 事务，先读后写，杜绝 BUSY_SNAPSHOT；
    - 防回退：只有新位置更大才前进，除非 completed；
    - completed=1 时强制清续播点（position_ms=0）且 completed 单调不回退；
    - 会话：本进程内每个 file_id 记一条 watch_sessions，切走 / 完成时收尾。
    """
    try:
        fid = int(file_id)
    except (TypeError, ValueError):
        return {"ok": False, "error": "文件 id 非法"}
    if fid <= 0:
        return {"ok": False, "error": "文件 id 非法"}
    pos = max(0, int(position_ms or 0))
    dur = max(0, int(duration_ms or 0))
    done = 1 if completed else 0
    start_sec = db.get_int("ignore_seconds_at_start", 30)
    min_percent = db.get_int("min_resume_percent", 5)
    # 续播点：看完清 0；片头太短 / 进度太低不生成
    if done:
        resume = 0
    elif pos < start_sec * 1000:
        resume = 0
    elif dur and pos / dur * 100 < min_percent:
        resume = 0
    else:
        resume = pos
    percent = round(pos / dur * 100, 2) if dur else 0.0
    stamp = db.now()
    with db.session(immediate=True) as conn:
        prev = conn.execute(
            "SELECT completed FROM watch_progress WHERE file_id = ?", (fid,)
        ).fetchone()
        if prev is None:
            conn.execute(
                "INSERT OR IGNORE INTO watch_progress(file_id, position_ms, duration_ms, "
                "percent, completed, play_count, first_played_at, last_played_at, updated_at) "
                "VALUES (?, ?, ?, ?, ?, 0, ?, ?, ?)",
                (fid, resume, dur, percent, done, stamp, stamp, stamp),
            )
        conn.execute(
            "UPDATE watch_progress SET "
            "position_ms = CASE WHEN ? = 1 THEN 0 WHEN ? > COALESCE(position_ms,0) THEN ? "
            "ELSE position_ms END, "
            "duration_ms = ?, percent = ?, completed = MAX(completed, ?), "
            "last_played_at = ?, updated_at = ? WHERE file_id = ?",
            (done, resume, resume, dur, percent, done, stamp, stamp, fid),
        )
        # 会话状态只认数据库，不用进程内存字典：守护与 HTTP 服务是两个进程，
        # 内存状态必然不同步；直接查「未结束会话」天然支持多进程共库与重启恢复。
        sess = conn.execute(
            "SELECT id FROM watch_sessions WHERE file_id = ? AND ended_at IS NULL "
            "ORDER BY id DESC LIMIT 1", (fid,),
        ).fetchone()
        if sess is None:
            conn.execute(
                "INSERT INTO watch_sessions(file_id, started_at, from_ms, to_ms, max_ms) "
                "VALUES (?, ?, ?, ?, ?)",
                (fid, stamp, pos, pos, pos),
            )
        else:
            conn.execute(
                "UPDATE watch_sessions SET to_ms = ?, max_ms = MAX(COALESCE(max_ms,0), ?) "
                "WHERE id = ?",
                (pos, pos, int(sess[0])),
            )
        if done:
            conn.execute(
                "UPDATE watch_sessions SET ended_at = ?, to_ms = ?, max_ms = ? "
                "WHERE file_id = ? AND ended_at IS NULL",
                (stamp, pos, pos, fid),
            )
        if dur:
            conn.execute(
                "UPDATE media_files SET duration_ms = ?, updated_at = ? "
                "WHERE id = ? AND COALESCE(duration_ms,0) = 0",
                (dur, stamp, fid),
            )
    return {"ok": True, "position_ms": resume, "completed": bool(done)}


class RemoteHandler(BaseHTTPRequestHandler):
    server_version = "MagicVideoPWA/1.0"
    # iOS Safari 对视频 Range 续播依赖 HTTP/1.1 的持久连接与精确 Content-Length；
    # 默认 HTTP/1.0 会让每次 Range 都断连，暂停后恢复容易卡在缓冲。
    protocol_version = "HTTP/1.1"

    @property
    def remote(self) -> RemoteConfig:
        return self.server.remote  # type: ignore[attr-defined]

    # ---- 响应辅助 ---------------------------------------------------------
    def _send(self, status: HTTPStatus, body: bytes, ctype: str,
              extra: dict[str, str] | None = None) -> None:
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass

    def _json(self, payload: Any, status: HTTPStatus = HTTPStatus.OK) -> None:
        self._send(status, _json_bytes(payload), "application/json; charset=utf-8")

    def _error(self, status: HTTPStatus, message: str) -> None:
        self._json({"ok": False, "error": message}, status)

    def _token(self, query: dict[str, list[str]]) -> str:
        header = self.headers.get("X-Magic-Token", "")
        if header:
            return header
        values = query.get("token") or []
        return values[0] if values else ""

    def _require_auth(self, query: dict[str, list[str]]) -> bool:
        if self.remote.authorized(self._token(query)):
            return True
        self._error(HTTPStatus.UNAUTHORIZED, "需要有效的远程访问 token")
        return False

    # ---- 路由 -------------------------------------------------------------
    def do_HEAD(self) -> None:  # noqa: N802 - BaseHTTPRequestHandler 契约
        self._route(head=True)

    def do_GET(self) -> None:  # noqa: N802
        self._route()

    def do_POST(self) -> None:  # noqa: N802
        self._route()

    def _route(self, head: bool = False) -> None:
        try:
            parts = urlsplit(self.path)
            path = unquote(parts.path)
            query = parse_qs(parts.query, keep_blank_values=True)
            # React 构建产物在 /assets/ 下；文件名带内容哈希，不含任何本机数据。
            if self.command in ("GET", "HEAD") and (
                path in PUBLIC_PATHS or path.startswith("/assets/")
            ):
                return self._static(path, head)
            if path == "/api/bridge" and self.command == "POST":
                return self._bridge(query)
            if path == "/api/report_progress" and self.command == "POST":
                return self._progress(query)
            if path == "/api/video_info" and self.command == "GET":
                return self._video_info(query)
            if path == "/api/subtitles" and self.command == "GET":
                return self._subtitle_list(query)
            m = re.fullmatch(r"/api/subtitle/(\d+)/(\d+)", path)
            if m and self.command == "GET":
                return self._subtitle_vtt(int(m.group(1)), int(m.group(2)), query)
            if path == "/api/transcode" and self.command == "POST":
                return self._transcode(query)
            m = re.fullmatch(r"/video/(\d+)", path)
            if m and self.command in ("GET", "HEAD"):
                return self._video(int(m.group(1)), query, head)
            m = _TOKEN_RE.fullmatch(path.removeprefix("/cover/")) if path.startswith("/cover/") else None
            if m and self.command in ("GET", "HEAD"):
                return self._cover(m.group(0), head)
            self._error(HTTPStatus.NOT_FOUND, "未找到该资源")
        except Exception as exc:  # noqa: BLE001 - 服务不能因单个请求崩掉
            try:
                self._error(HTTPStatus.INTERNAL_SERVER_ERROR, f"服务内部错误：{exc}")
            except Exception:
                pass

    def _read_json(self) -> dict:
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            return {}
        if length <= 0 or length > 2 * 1024 * 1024:
            return {}
        try:
            data = json.loads(self.rfile.read(length).decode("utf-8"))
            return data if isinstance(data, dict) else {}
        except (ValueError, UnicodeDecodeError):
            return {}

    def _bridge(self, query: dict[str, list[str]]) -> None:
        if not self._require_auth(query):
            return
        body = self._read_json()
        name = str(body.get("name") or "")
        args = body.get("args") or []
        if not isinstance(args, list):
            return self._error(HTTPStatus.BAD_REQUEST, "args 必须是数组")
        self._json(call_api(self.remote, name, args))

    def _progress(self, query: dict[str, list[str]]) -> None:
        if not self._require_auth(query):
            return
        body = self._read_json()
        result = report_progress(
            body.get("file_id"), body.get("position_ms", 0),
            body.get("duration_ms", 0), bool(body.get("completed")),
        )
        self._json(result)

    def _video_info(self, query: dict[str, list[str]]) -> None:
        """探测某文件能否在 Safari 直传，否则给出转码状态。前端据此决定播放策略。"""
        if not self._require_auth(query):
            return
        try:
            fid = int((query.get("id") or ["0"])[0])
        except (TypeError, ValueError):
            return self._error(HTTPStatus.BAD_REQUEST, "id 非法")
        target, err = resolve_video_path(fid)
        if target is None:
            return self._json({"ok": False, "error": err})
        row = db.row("SELECT filename, duration_ms FROM media_files WHERE id = ?", (fid,)) or {}
        direct = not transcoder.needs_transcode(target)
        payload: dict[str, Any] = {
            "ok": True, "file_id": fid,
            "filename": row.get("filename") or target.name,
            "duration_ms": int(row.get("duration_ms") or 0),
            "direct": direct,
            "mime": "video/mp4" if direct else "video/mp4",
            "transcode": None,
        }
        if not direct:
            state = transcoder.job_status(fid)
            payload["transcode"] = state
            # 后端探测到源文件需要转码但未开始时，不在 GET 里自动启动（GET 应无副作用），
            # 由前端拿到状态后显式 POST /api/transcode 触发。
        self._json(payload)

    def _subtitle_candidates(self, fid: int) -> tuple[Path | None, list[dict]]:
        """取某视频的字幕候选；路径必须过视频白名单，且不向外暴露本机绝对路径。"""
        target, _err = resolve_video_path(fid)
        if target is None:
            return None, []
        cands = subtitles.scan(target)
        # 只暴露前端需要的字段；path 只在服务端内部用 index 引用，绝不回传。
        safe = [{"index": i, "name": c["name"], "ext": c["ext"],
                 "score": int(c["score"]), "season": c.get("season"),
                 "episode": c.get("episode")} for i, c in enumerate(cands)]
        return target, safe

    def _subtitle_list(self, query: dict[str, list[str]]) -> None:
        if not self._require_auth(query):
            return
        try:
            fid = int((query.get("id") or ["0"])[0])
        except (TypeError, ValueError):
            return self._error(HTTPStatus.BAD_REQUEST, "id 非法")
        _target, cands = self._subtitle_candidates(fid)
        # 与 /api/bridge 保持一致的 {ok, result} 外壳，前端统一取 .result
        self._json({"ok": True, "result": {"file_id": fid, "subtitles": cands}})

    def _subtitle_vtt(self, fid: int, index: int, query: dict[str, list[str]]) -> None:
        """按 index 返回转换后的 WebVTT：index 来自服务端扫描结果，杜绝路径穿越。"""
        if not self._require_auth(query):
            return
        target, cands = self._subtitle_candidates(fid)
        if target is None:
            return self._error(HTTPStatus.NOT_FOUND, "视频不存在")
        if index < 0 or index >= len(cands):
            return self._error(HTTPStatus.NOT_FOUND, "字幕不存在")
        full = subtitles.scan(target)
        if index >= len(full):
            return self._error(HTTPStatus.NOT_FOUND, "字幕不存在")
        src = Path(full[index]["path"])
        name = full[index]["name"]
        # 复用扫描结果里的路径，但仍二次校验它落在视频目录（或其字幕子目录）内，
        # 防止字幕扫描规则将来变化时被绕过。
        allowed = {target.parent.resolve()}
        allowed.update((target.parent / d).resolve() for d in subtitles._SUB_DIRS if d)
        try:
            if src.resolve().parent not in allowed:
                return self._error(HTTPStatus.FORBIDDEN, "字幕不在允许的目录内")
        except OSError:
            return self._error(HTTPStatus.NOT_FOUND, "字幕路径无效")
        cached = subtitles.webvtt_cache_file(fid, name)
        if not cached.is_file() or cached.stat().st_size == 0:
            try:
                mtime = src.stat().st_mtime
            except OSError:
                mtime = 0
            # 源文件比缓存新则重转：缓存文件名不含 mtime，用相邻 .stamp 记录。
            stamp = cached.with_suffix(".stamp")
            if cached.is_file() and stamp.is_file():
                try:
                    if float(stamp.read_text(encoding="utf-8").strip() or 0) >= mtime:
                        return self._serve_vtt(cached)
                except (OSError, ValueError):
                    pass
            ok, err = subtitles.to_webvtt(src, cached)
            if not ok:
                return self._json({"ok": False, "error": err}, HTTPStatus.SERVICE_UNAVAILABLE)
            try:
                stamp.write_text(str(mtime), encoding="utf-8")
            except OSError:
                pass
        return self._serve_vtt(cached)

    def _serve_vtt(self, path: Path) -> None:
        try:
            body = path.read_bytes()
        except OSError as exc:
            return self._error(HTTPStatus.INTERNAL_SERVER_ERROR, f"读取字幕失败：{exc}")
        self._send(HTTPStatus.OK, body, "text/vtt; charset=utf-8",
                   {"Cache-Control": "private, max-age=86400"})

    def _transcode(self, query: dict[str, list[str]]) -> None:
        """显式触发/查询转码。POST 有副作用，前端确认要播该文件时才调用。"""
        if not self._require_auth(query):
            return
        body = self._read_json()
        try:
            fid = int(body.get("file_id") or (query.get("id") or ["0"])[0])
        except (TypeError, ValueError):
            return self._error(HTTPStatus.BAD_REQUEST, "file_id 非法")
        target, err = resolve_video_path(fid)
        if target is None:
            return self._error(HTTPStatus.NOT_FOUND, err)
        if not transcoder.needs_transcode(target):
            return self._json({"ok": True, "state": "direct", "progress": 100})
        row = db.row("SELECT duration_ms FROM media_files WHERE id = ?", (fid,)) or {}
        state = transcoder.ensure_transcoded(fid, str(target), int(row.get("duration_ms") or 0))
        self._json({"ok": state["state"] != "failed", **state})

    def _static(self, path: str, head: bool) -> None:
        rel = "index.html" if path == "/" else path.lstrip("/")
        target = (self.remote.web_dir / rel).resolve(strict=False)
        try:
            target.relative_to(self.remote.web_dir.resolve(strict=False))
        except ValueError:
            return self._error(HTTPStatus.FORBIDDEN, "禁止访问")
        if not target.is_file():
            return self._error(HTTPStatus.NOT_FOUND, "未找到该资源")
        ctype = mimetypes.guess_type(str(target))[0] or "application/octet-stream"
        if ctype.startswith("text/") or ctype in ("application/javascript", "application/json"):
            ctype += "; charset=utf-8"
        try:
            body = b"" if head else target.read_bytes()
        except OSError as exc:
            return self._error(HTTPStatus.INTERNAL_SERVER_ERROR, f"读取失败：{exc}")
        # 注入一个只有远程 PWA 服务才会写的标志：pwa.js 据此判定要不要接管桥接，
        # 桌面 WebView2 从本地文件加载时没有这个 meta，shim 自动跳过。
        if not head and rel in ("index.html", "player.html") and b"</head>" in body:
            body = body.replace(
                b"</head>",
                b'<meta name="magic-pwa" content="1"><script>window.__MAGIC_PWA_SERVED__=1;</script></head>',
                1,
            )
        self._send(HTTPStatus.OK, body, ctype)

    def _video(self, file_id: int, query: dict[str, list[str]], head: bool) -> None:
        if not self._require_auth(query):
            return
        target, err = resolve_video_path(file_id)
        if target is None:
            return self._error(HTTPStatus.NOT_FOUND, err)
        # Safari 播不了 MKV/老格式：若已有转码缓存，改送缓存的 H264/AAC MP4；
        # 否则返回 409 + 状态，前端据此触发转码并轮询。
        if transcoder.needs_transcode(target):
            cached = transcoder.cache_file(file_id)
            if not cached.is_file():
                state = transcoder.job_status(file_id)
                # 用统一响应出口：HTTP/1.1 下缺 Content-Length 会让 Safari 一直等 body，
                # 表现就是「暂停后卡住」。这里必须带长度，不能手写 headers。
                self._json({"ok": False, "need_transcode": True, **state}, HTTPStatus.CONFLICT)
                return
            target = cached
        size = target.stat().st_size
        ctype = "video/mp4"  # 直传或转码缓存都是 MP4 容器
        range_header = self.headers.get("Range", "")
        start, end = 0, size - 1
        partial = False
        if range_header:
            m = re.fullmatch(r"bytes=(\d*)-(\d*)", range_header.strip())
            if m:
                s, e = m.group(1), m.group(2)
                if s:
                    start = int(s)
                    end = int(e) if e else size - 1
                else:
                    # 后缀范围 bytes=-500：取末尾 500 字节
                    suffix = int(e) if e else 0
                    start = max(0, size - suffix) if suffix else 0
                    end = size - 1
                if start >= size or start > end:
                    self.send_response(HTTPStatus.REQUESTED_RANGE_NOT_SATISFIABLE)
                    self.send_header("Content-Range", f"bytes */{size}")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                end = min(end, size - 1)
                # 无上界请求（bytes=N-）封顶，避免单次响应写出整个大文件阻塞连接。
                end = min(end, start + MAX_RANGE_BYTES - 1)
                partial = True
        length = end - start + 1
        status = HTTPStatus.PARTIAL_CONTENT if partial else HTTPStatus.OK
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "private, max-age=3600")
        if partial:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        if head:
            return
        try:
            with target.open("rb") as fh:
                fh.seek(start)
                remaining = length
                while remaining > 0:
                    chunk = fh.read(min(256 * 1024, remaining))
                    if not chunk:
                        break
                    self.wfile.write(chunk)
                    remaining -= len(chunk)
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass

    def _cover(self, name: str, head: bool) -> None:
        target = (config.COVER_DIR / name).resolve(strict=False)
        try:
            target.relative_to(config.COVER_DIR.resolve(strict=False))
        except ValueError:
            return self._error(HTTPStatus.FORBIDDEN, "禁止访问")
        if not target.is_file():
            return self._error(HTTPStatus.NOT_FOUND, "封面不存在")
        body = b"" if head else target.read_bytes()
        self._send(HTTPStatus.OK, body, "image/jpeg",
                   {"Cache-Control": "public, max-age=86400"})

    def log_message(self, fmt: str, *args: Any) -> None:
        # 默认会打到 stderr；精简为只记错误与访问，避免刷屏
        if self.path.startswith("/api/") or os.environ.get("MAGIC_VIDEO_REMOTE_VERBOSE"):
            sys.stderr.write("%s - %s\n" % (self.address_string(), fmt % args))


class RemoteServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address: tuple[str, int], remote: RemoteConfig):
        self.remote = remote
        # TCPServer 默认 AF_INET；绑定 :: / ::1 / 具体 IPv6 时必须切到 AF_INET6，
        # 否则 socket.bind() 直接抛 "Address family for hostname not supported"。
        self.address_family = socket.AF_INET6 if is_ipv6_host(address[0]) else socket.AF_INET
        if self.address_family == socket.AF_INET6:
            # 绑定通配地址 :: 时开双栈，让 IPv4 客户端（127.0.0.1/内网 IP）也能连，
            # 与 IPv4 侧绑 0.0.0.0 的语义一致；绑 ::1 等具体地址则保持纯 IPv6。
            # 个别系统不支持切换时静默降级为纯 IPv6，不影响 IPv6 访问。
            self.ipv6_v6only = False
        super().__init__(address, RemoteHandler)

    def server_bind(self):
        # Windows 上 IPV6_V6ONLY 默认 1，不开双栈则 IPv4 连不上 ::；在 bind 前
        # 主动关掉（基类不处理这项），个别系统不支持时静默降级为纯 IPv6。
        if self.address_family == socket.AF_INET6 and getattr(self, "ipv6_v6only", False) is False:
            try:
                self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
            except OSError:
                pass
        super().server_bind()


def create_server(host: str = "127.0.0.1", port: int = 8766, *,
                  api: Any | None = None, token: str = "",
                  web_dir: Path | None = None) -> RemoteServer:
    """工厂函数：测试可在 super().setUp() 之后构造，避免 import 期连真实库。

    ``host`` 含冒号（``::`` / ``::1`` / 具体 IPv6）时自动用 AF_INET6；``::``
    默认开双栈，IPv4 与 IPv6 客户端都可访问。
    """
    return RemoteServer((host, port), RemoteConfig(api=api, token=token, web_dir=web_dir))


def serve_forever(host: str | None = None, port: int | None = None,
                  token: str | None = None) -> None:
    db.init_db()
    final_host = host if host is not None else str(db.get_setting("remote_bind", "127.0.0.1"))
    final_port = port if port is not None else db.get_int("remote_port", config.DEFAULTS["remote_port"])
    final_token = token if token is not None else str(db.get_setting("remote_token") or "")
    if not final_token:
        print("错误：尚未设置远程访问 token。请在桌面端「后台进程」页的「iPhone 远程服务」"
              "卡片里设置访问口令，或运行：python -m app.remote_server --token <你的口令>",
              file=sys.stderr)
        raise SystemExit(2)
    server = create_server(final_host, final_port, token=final_token)
    # 绑定 :: 时给一个本机可用的 IPv6 回环地址，比 [::]（通配）更直观；
    # 其他地址（含 ::1、具体 IPv6、IPv4）直接格式化，IPv6 自动加方括号。
    display_host = "::1" if final_host.strip() == "::" else final_host
    print(f"Magic Video PWA 服务已启动：{access_url(display_host, final_port)}")
    if is_ipv6_host(final_host):
        print(" 已启用 IPv6；绑定 :: 时同时接受 IPv4 客户端（双栈）。")
    print(" iPhone Safari 打开后「添加到主屏幕」；请只通过组网隧道访问，勿暴露公网。")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


def main() -> None:
    parser = argparse.ArgumentParser(description="Magic Video 的 iPhone PWA 远程服务")
    parser.add_argument("--host", help="绑定地址，默认读设置 remote_bind")
    parser.add_argument("--port", type=int, help="端口，默认读设置 remote_port")
    parser.add_argument("--token", help="访问口令；设置后优先于库里的 remote_token")
    args = parser.parse_args()
    serve_forever(args.host, args.port, args.token)


if __name__ == "__main__":
    main()
