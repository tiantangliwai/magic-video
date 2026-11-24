"""视频转码：把 Safari 播不了的 MKV/老格式按需转成 H264+AAC 的 MP4 缓存。

设计要点（见 docs/PWA_DEPLOY.md）：

- **为什么需要**：iPhone Safari 的 <video> 原生只认 MP4(H264/AAC)/HLS。片库实测
  63% 是 MKV（大量 HEVC-10bit + FLAC/Opus），Safari 完全解不了。本模块把这类文件
  转成 H264(8bit)+AAC 的 faststart MP4，Range 流沿用现有 /video/<id>。
- **ffmpeg 来源**：不下载、不捆绑。优先 PATH，其次本机 Jellyfin 自带的 ffmpeg
  （功能完整，含 NVENC/libx264/libass），最后读设置项 remote_ffmpeg 自定义路径。
- **编码器**：优先 h264_nvenc（本机 RTX 4060 Ti 实测 5s/1080p 片段转码正常），
  失败自动降级 libx264 软转。音频统一 AAC。加 +faststart 便于拖动/续播。
- **缓存**：按 file_id 落到 data_dir/transcoded/<id>.mp4；原子替换（先写 .part）。
  源文件存在即视为可复用，服务重启后状态自动恢复（不依赖进程内存）。
- **并发**：同一 file_id 只起一个转码线程，其余请求复用同一 Job 读进度。
- **不碰真实库**：本模块只读 media_files 元数据（由调用方传入），不写库。
"""
from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

from . import config

# 直接可播的容器（H264/AAC 通常无需转码）；其余一律转。
DIRECT_EXT = {".mp4", ".m4v", ".mov"}

# ffmpeg 候选路径：PATH → Jellyfin 自带 → 设置项（由 ensure_ffmpeg 追加）。
_FFMPEG_CANDIDATES = (
    "D:/tool/Jellyfin/Server/ffmpeg.exe",
    "C:/Program Files/Jellyfin/Server/ffmpeg.exe",
    "D:/Program Files/Jellyfin/Server/ffmpeg.exe",
)

_CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def ffmpeg_path() -> Path | None:
    """探测可用的 ffmpeg 可执行文件；找不到返回 None。"""
    found = shutil.which("ffmpeg")
    if found:
        return Path(found)
    for cand in _FFMPEG_CANDIDATES:
        p = Path(cand)
        if p.is_file():
            return p
    # 设置项允许自定义（如绿色版放 D:/tool/ffmpeg/bin/ffmpeg.exe）
    try:
        from . import db
        custom = str(db.get_setting("remote_ffmpeg") or "").strip()
        if custom and Path(custom).is_file():
            return Path(custom)
    except Exception:  # noqa: BLE001 - 未建库/测试环境不应让探测崩掉
        pass
    return None


def cache_dir() -> Path:
    p = config.DATA_DIR / "transcoded"
    p.mkdir(parents=True, exist_ok=True)
    return p


def cache_file(file_id: int) -> Path:
    return cache_dir() / f"{int(file_id)}.mp4"


def needs_transcode(path: str | Path) -> bool:
    """是否需要转码。MP4/M4V/MOV 直传，其余转。"""
    return Path(str(path or "")).suffix.lower() not in DIRECT_EXT


@dataclass
class TranscodeJob:
    file_id: int
    state: str = "idle"          # idle | transcoding | ready | failed
    progress: int = 0            # 0..100
    error: str = ""
    started_at: float = field(default_factory=time.time)
    encoder: str = ""            # nvenc | libx264

    def snapshot(self) -> dict:
        return {
            "state": self.state,
            "progress": int(self.progress),
            "error": self.error,
            "encoder": self.encoder,
        }


_jobs: dict[int, TranscodeJob] = {}
_jobs_lock = threading.Lock()


def job_status(file_id: int) -> dict:
    """查询转码状态；缓存文件在就报 ready（跨进程/重启恢复）。"""
    fid = int(file_id)
    with _jobs_lock:
        job = _jobs.get(fid)
    if job and job.state == "ready":
        return job.snapshot()
    if cache_file(fid).is_file():
        return {"state": "ready", "progress": 100, "error": "", "encoder": "cached"}
    if job:
        return job.snapshot()
    return {"state": "idle", "progress": 0, "error": "", "encoder": ""}


def _parse_progress(line: str) -> int | None:
    """解析 ffmpeg -progress 的 out_time_ms（微秒）不太好换算，用 out_time=HH:MM:SS.xx。"""
    m = re.match(r"out_time=(\d+):(\d+):(\d+(?:\.\d+)?)", line.strip())
    if not m:
        return None
    h, mi, s = int(m.group(1)), int(m.group(2)), float(m.group(3))
    return int(h * 3600 + mi * 60 + s)


def _run_ffmpeg(cmd: list[str], job: TranscodeJob, duration_s: float) -> bool:
    """执行转码，实时更新 job.progress。返回是否成功。"""
    proc = subprocess.Popen(
        cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        text=True, encoding="utf-8", errors="replace",
        creationflags=_CREATE_NO_WINDOW,
    )
    assert proc.stdout is not None
    for line in proc.stdout:
        secs = _parse_progress(line)
        if secs is not None and duration_s > 0:
            job.progress = min(99, int(secs / duration_s * 100))
    stderr = proc.stderr.read() if proc.stderr else ""
    ret = proc.wait()
    if ret != 0:
        job.error = (stderr or "").strip().splitlines()[-1][:300] if stderr else f"ffmpeg 退出码 {ret}"
        return False
    return True


def _build_cmd(ffmpeg: Path, src: Path, tmp: Path, encoder: str) -> list[str]:
    if encoder == "nvenc":
        vcodec = ["-c:v", "h264_nvenc", "-preset", "p4", "-cq", "23"]
    else:
        vcodec = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "23"]
    return [
        str(ffmpeg), "-hide_banner", "-loglevel", "error", "-nostdin", "-y",
        "-i", str(src),
        "-map", "0:v:0", "-map", "0:a:0?",
        *vcodec, "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-b:a", "128k",
        "-f", "mp4",  # 输出是 .part 临时名，必须显式指定容器，否则 ffmpeg 无法推断
        "-movflags", "+faststart",
        "-progress", "pipe:1", "-nostats",
        str(tmp),
    ]


def _worker(job: TranscodeJob, src: Path, ffmpeg: Path, duration_ms: int) -> None:
    """后台线程：NVENC 优先，失败降级 libx264；成功后原子替换缓存。"""
    try:
        duration_s = max(0.0, float(duration_ms or 0) / 1000.0)
        final = cache_file(job.file_id)
        tmp = final.with_suffix(".part")
        job.state = "transcoding"
        job.progress = 0
        job.encoder = "nvenc"
        cmd = _build_cmd(ffmpeg, src, tmp, "nvenc")
        ok = _run_ffmpeg(cmd, job, duration_s)
        if not ok and not _nvenc_hint(job.error):
            # NVENC 失败（不支持/驱动问题/被占）→ 清错降级软转；
            # 源文件损坏等明确与编码器无关的错误不重试。
            job.error = ""
            job.encoder = "libx264"
            job.progress = 0
            ok = _run_ffmpeg(_build_cmd(ffmpeg, src, tmp, "libx264"), job, duration_s)
        if ok and tmp.is_file() and tmp.stat().st_size > 0:
            os.replace(tmp, final)
            job.state = "ready"
            job.progress = 100
            job.error = ""
        else:
            job.state = "failed"
            if not job.error:
                job.error = "转码未产出文件"
    except Exception as exc:  # noqa: BLE001 - 后台线程不能静默死掉
        job.state = "failed"
        job.error = str(exc)[:300]
    finally:
        try:
            tmp = cache_file(job.file_id).with_suffix(".part")
            if tmp.is_file():
                tmp.unlink()
        except OSError:
            pass


def _nvenc_hint(err: str) -> bool:
    """判断错误是否明确与 NVENC 无关（如源文件损坏），没必要降级。"""
    if not err:
        return False
    return any(k in err.lower() for k in ("no such file", "invalid data", "moov atom not found"))


def ensure_transcoded(file_id: int, src_path: str, duration_ms: int = 0) -> dict:
    """确保转码已启动/完成。返回当前状态快照。源文件不存在返回 failed。"""
    fid = int(file_id)
    st = job_status(fid)
    if st["state"] in ("ready", "transcoding"):
        return st
    src = Path(str(src_path or ""))
    if not src.is_file():
        return {"state": "failed", "progress": 0, "error": "源文件不存在或已被移动", "encoder": ""}
    ffmpeg = ffmpeg_path()
    if ffmpeg is None:
        return {"state": "failed", "progress": 0,
                "error": "未找到 ffmpeg：请安装 ffmpeg 或装 Jellyfin（用其自带 ffmpeg）", "encoder": ""}
    with _jobs_lock:
        if fid in _jobs and _jobs[fid].state == "transcoding":
            return _jobs[fid].snapshot()
        job = TranscodeJob(file_id=fid, state="transcoding")
        _jobs[fid] = job
    t = threading.Thread(target=_worker, args=(job, src, ffmpeg, duration_ms), daemon=True,
                         name=f"transcode-{fid}")
    t.start()
    return job.snapshot()


def clear_cache(file_id: int) -> None:
    """清掉某文件的转码缓存（如源文件更新后手动重建）。"""
    fid = int(file_id)
    with _jobs_lock:
        _jobs.pop(fid, None)
    for p in (cache_file(fid), cache_file(fid).with_suffix(".part")):
        try:
            if p.is_file():
                p.unlink()
        except OSError:
            pass
