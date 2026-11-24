"""全局路径与默认配置（不依赖数据库，可安全被任何模块导入）。

源码版/打包版：资源在源码根 / PyInstaller 解压目录，数据统一放在
``D:\\magicvideo``（用户指定，避免 C 盘增长、便于备份）。
``MAGIC_VIDEO_DATA_DIR`` 优先级最高，绿色版 ``portable.txt`` 次之。
"""
from __future__ import annotations

import os
import sys
from pathlib import Path

APP_PACKAGE_DIR = Path(__file__).resolve().parent
SOURCE_ROOT = APP_PACKAGE_DIR.parent

# 用户指定：播放记录、封面、日志统一放 D 盘，不再写 %APPDATA%。
# 两种运行形态共用一个默认值，守护进程 / 开机自启（不继承环境变量）才不会写错库。
DEFAULT_DATA_DIR = Path("D:/magicvideo")


def resolve_layout(
    *,
    frozen: bool = False,
    bundle_dir: str | Path | None = None,
    exe_dir: str | Path | None = None,
    appdata_dir: str | Path | None = None,
    data_override: str = "",
    portable: bool = False,
    source_root: str | Path | None = None,
    default_data_dir: str | Path | None = None,
) -> tuple[Path, Path]:
    """纯函数：返回 ``(资源根目录, 数据目录)``，方便单元测试直接验证。

    数据目录优先级（源码版与打包版一致）：
    ``MAGIC_VIDEO_DATA_DIR`` > 绿色版 ``portable.txt``（仅打包版）> ``DEFAULT_DATA_DIR``。
    ``appdata_dir`` 仅为兼容旧调用保留，不再参与默认值计算。
    """
    src = Path(source_root or SOURCE_ROOT)
    default_dir = Path(default_data_dir or DEFAULT_DATA_DIR)
    if not frozen:
        data_dir = Path(data_override).expanduser() if data_override else default_dir
        return src, data_dir

    bundle = Path(bundle_dir or src)
    if data_override:
        data_dir = Path(data_override).expanduser()
    elif portable:
        data_dir = Path(exe_dir or src) / "data"
    else:
        data_dir = default_dir
    return bundle, data_dir


FROZEN = bool(getattr(sys, "frozen", False))
BUNDLE_DIR = Path(getattr(sys, "_MEIPASS", SOURCE_ROOT))
EXE_DIR = Path(sys.executable).resolve().parent if FROZEN else SOURCE_ROOT
APPDATA_DIR = Path(os.environ.get("APPDATA") or (Path.home() / "AppData" / "Roaming"))
PORTABLE = (EXE_DIR / "portable.txt").exists() if FROZEN else False
DATA_OVERRIDE = os.environ.get("MAGIC_VIDEO_DATA_DIR", "")

RESOURCE_DIR, DATA_DIR = resolve_layout(
    frozen=FROZEN,
    bundle_dir=BUNDLE_DIR,
    exe_dir=EXE_DIR,
    data_override=DATA_OVERRIDE,
    portable=PORTABLE,
    source_root=SOURCE_ROOT,
)

# APP_DIR 兼容既有引用：源码版是项目根，打包版是随包分发的资源根（含 docs/ 与 CHANGELOG.md）
APP_DIR = RESOURCE_DIR
WEB_DIR = RESOURCE_DIR / "web"
DB_PATH = DATA_DIR / "library.db"
COVER_DIR = DATA_DIR / "covers"
# 随包分发的公共封面资产（仓库 assets/covers/，含 index.json）。
# 只读来源：仅在 COVER_DIR 缺图时单向复制过去，绝不反向写安装目录。
BUNDLED_COVER_DIR = RESOURCE_DIR / "assets" / "covers"
LOG_DIR = DATA_DIR / "logs"
BUILTIN_ALIAS_FILE = RESOURCE_DIR / "app" / "data" / "aliases_builtin.json"
ALIAS_IMPORT_FILE = DATA_DIR / "alias_import.json"

POTPLAYER_DEFAULT = Path(r"D:\tool\DAUM\PotPlayer\PotPlayerMini64.exe")

VIDEO_EXTS = {
    ".mkv", ".mp4", ".avi", ".m4v", ".mov", ".wmv", ".flv", ".ts",
    ".m2ts", ".webm", ".rmvb", ".rm", ".mpg", ".mpeg", ".vob", ".3gp",
}
# 外置字幕扩展名：仅用于「视频同目录字幕扫描」，不进媒体库（scanner 仍只收 VIDEO_EXTS）
SUBTITLE_EXTS = {".ass", ".srt", ".ssa", ".vtt", ".sub", ".sup"}
IGNORE_DIR_NAMES = {"$RECYCLE.BIN", "System Volume Information", ".git", "node_modules"}
IGNORE_NAME_PATTERNS = ("sample", "trailer", "特典", "SP", "NCOP", "NCED", "Menu", "Preview")

DEFAULTS = {
    "potplayer_path": str(POTPLAYER_DEFAULT),
    "poll_interval_sec": 3,
    # 播放前蓝牙音箱保障（2026-11-17）：填目标音箱名（子串匹配，大小写不敏感），
    # 起播时若它 ACTIVE 但非默认则切回默认；链路断则提示去系统蓝牙设置。空=禁用。
    "bluetooth_speaker_name": "",
    # 完成判定四阈值（v0.1.6 可配置）：位置比例 ≥ complete_percent 或剩余比例
    # ≤ ignore_percent_at_end 判已看完并清续播点；位置比例 < min_resume_percent
    # 或播放时长 < ignore_seconds_at_start 秒时不生成续播点。
    # 默认值刻意保守：30 秒片头 + 5% 下限，既能挡掉「点开 3 秒生成续播」，
    # 又不影响正常观看（60 秒 / 5% 仍照常记录，见 tests/test_watcher.py）。
    "complete_percent": 90,
    "min_resume_percent": 5,
    "ignore_seconds_at_start": 30,
    "ignore_percent_at_end": 8,
    "recording_enabled": 1,
    # 看完一集自动把它补进「看过的列表」（守护侧完成即同步 + 打开列表时静默兜底）。
    # 默认开：用户明确要求「不能总是靠我自己点按钮」。关掉只保留手动同步按钮。
    "auto_sync_watched": 1,
    "autostart": 0,  # 开机自启：写 HKCU Run 注册表项，只影响系统登录时
    # 主窗口启动时自动拉起托盘守护（默认开）。与 autostart（开机自启）、
    # recording_enabled（守护是否写历史）语义互不重叠；可在设置页关闭。
    "daemon_auto_start": 1,
    "http_proxy": "",
    "metadata_source": "cache_first",
    "bangumi_base": "https://api.bgm.tv",
    # 刮削限速与缓存（v0.1.6）：Bangumi 对匿名请求有限流，批量匹配 500 条标题时
    # 4 线程并发无间隔会直接吃 429。默认 250ms 间隔（官方建议 ≥200ms），
    # 429/503 后退避 120 秒再试，而不是永久熔断整批。
    # online_cache_ttl_days=0 表示成功结果长期有效；负缓存（查无/失败）
    # 默认 6 小时过期，避免把「当时没查到」永久固化成结论。
    "bangumi_rate_ms": 250,
    "bangumi_backoff_sec": 120,
    "online_negative_ttl_sec": 21600,
    "online_cache_ttl_days": 0,
    # 列表展示标题偏好（v0.1.6）：cn = 中文名优先（默认），orig = 原名（日文/英文）优先。
    # 纯展示层偏好，不改数据库里的匹配结果。
    "title_lang_pref": "cn",
    "window_width": 1180,
    "window_height": 780,
    # 海报墙每行卡片数：0=按窗口宽度自动（minmax 150px，原有行为），
    # 2~10=固定列数（列越少封面图越大）。解决「窗口最大化后一行挤很多张、图太小」。
    "poster_columns": 0,
    "minimize_to_tray": 1,
    "theme": "light",  # 展示风格：light(白) / dark(黑)，存 SQLite 而非 localStorage（窗口是 private_mode）
    # 默认在软件内播放 PotPlayer；任何一步嵌入失败都会自动降级为独立窗口
    "embed_player": 1,
    # Obsidian 知识沉淀：vault 留空表示自动探测（仅有一个 vault 时才自动采用）
    "obsidian_vault": "",
    "obsidian_folder": "Magic Video",
    "obsidian_auto_sync": 0,
    # 全盘快搜（Everything）：留空即使用 app/everything.py 里的默认路径。
    # es.exe 是官方命令行客户端（MIT），主程序路径只用于「打开 Everything」快捷按钮。
    "everything_es_path": "",
    "everything_http_url": "",
    "everything_http_user": "",
    "everything_http_pass": "",
    "everything_app_path": "",
    # 视频黑名单（用户 2026-11-15 要求）：名称包含任一关键词的视频在所有展示位置
    # 默认隐藏；「启用黑名单」默认开启，关闭后正常展示全部。只是展示层过滤，
    # 不删库、不改 media_files、不影响播放记录与追剧清单本身。
    "blacklist_enabled": 1,
    "video_blacklist": (
        "daas,sone,ssis,三上悠亚,FC2PPV,fsdss,dass,cjod,mizd,ipx,jul,北野未奈,mdb,"
        "冲田杏梨,春菜,miaa,mida,mvsd.naiad,小早川,mmpk,n房间,pakx,pfes,potplayer,"
        "未步奈奈,pred,rctd.rki,royd,same,sone,sps,ssni,stars-,start-,suji,tysf,ure,waaa,ymdd"
    ),
    # 路径黑名单（用户 2026-11-18 要求）：路径包含任一片段的视频在展示位置隐藏，
    # 默认空（不屏蔽任何路径）。与名称黑名单共用 blacklist_enabled 开关，
    # 只影响展示，不删文件 / 不动播放记录。分隔符同名称词表。
    "video_blacklist_paths": "",
    # iPhone PWA 远程服务：独立 HTTP 进程，不随主窗口 / 守护自动启动，
    # 由用户在「后台进程」页点按钮启停（等价于 python -m app.remote_server）。
    # 端口 8766（避开部分用户本机「副屏看板」占用的 8765）；remote_bind 默认
    # 127.0.0.1（仅本机），手机要访问需改成 0.0.0.0。
    # remote_token 留空时服务拒绝启动；token 存在库里、不进命令行。
    "remote_port": 8766,
    "remote_bind": "127.0.0.1",
    "remote_token": "",
}


def ensure_dirs() -> None:
    for directory in (DATA_DIR, COVER_DIR, LOG_DIR):
        directory.mkdir(parents=True, exist_ok=True)
