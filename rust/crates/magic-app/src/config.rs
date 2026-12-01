//! 路径与默认配置：复刻 app/config.py 的布局解析。
//! 数据目录优先级：MAGIC_VIDEO_DATA_DIR > 绿色版 portable.txt > D:/magicvideo。

use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Layout {
    pub resource_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl Layout {
    /// 源码版：资源根=exe 所在的项目根（打包后为 bundle 根），数据根按覆盖/默认。
    pub fn resolve(frozen: bool, exe_dir: &PathBuf, data_override: &str, portable: bool) -> Self {
        let default_data = PathBuf::from("D:/magicvideo");
        let data_dir = if !data_override.is_empty() {
            expand_user(PathBuf::from(data_override))
        } else if frozen && portable {
            exe_dir.join("data")
        } else {
            default_data
        };
        let resource_dir = if frozen { exe_dir.clone() } else { exe_dir.clone() };
        Self { resource_dir, data_dir }
    }

    pub fn web_dir(&self) -> PathBuf { self.resource_dir.join("web") }
    pub fn db_path(&self) -> PathBuf { self.data_dir.join("library.db") }
    pub fn cover_dir(&self) -> PathBuf { self.data_dir.join("covers") }
    pub fn bundled_cover_dir(&self) -> PathBuf { self.resource_dir.join("assets").join("covers") }
}

fn expand_user(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
        if let Ok(home) = std::env::var("USERPROFILE") {
            return PathBuf::from(home).join(rest);
        }
    }
    p
}

/// 与 app/config.py::DEFAULTS 逐项对齐（Python init_db 用 str(value) 写入）。
/// 零 Python 产物首次启动必须自己灌默认值，否则设置页与守护阈值读不到东西。
pub fn defaults() -> HashMap<String, String> {
    let pairs = [
        ("potplayer_path", r"D:\tool\DAUM\PotPlayer\PotPlayerMini64.exe"),
        ("poll_interval_sec", "3"),
        ("bluetooth_speaker_name", ""),
        ("complete_percent", "90"),
        ("min_resume_percent", "5"),
        ("ignore_seconds_at_start", "30"),
        ("ignore_percent_at_end", "8"),
        ("recording_enabled", "1"),
        ("auto_sync_watched", "1"),
        ("autostart", "0"),
        ("daemon_auto_start", "1"),
        ("http_proxy", ""),
        ("metadata_source", "cache_first"),
        ("bangumi_base", "https://api.bgm.tv"),
        ("bangumi_rate_ms", "250"),
        ("bangumi_backoff_sec", "120"),
        ("online_negative_ttl_sec", "21600"),
        ("online_cache_ttl_days", "0"),
        ("title_lang_pref", "cn"),
        ("window_width", "1180"),
        ("window_height", "780"),
        ("poster_columns", "0"),
        ("minimize_to_tray", "1"),
        ("theme", "light"),
        ("embed_player", "1"),
        ("obsidian_vault", ""),
        ("obsidian_folder", "Magic Video"),
        ("obsidian_auto_sync", "0"),
        ("everything_es_path", ""),
        ("everything_http_url", ""),
        ("everything_http_user", ""),
        ("everything_http_pass", ""),
        ("everything_app_path", ""),
        ("blacklist_enabled", "1"),
        ("video_blacklist",
         concat!(
             "daas,sone,ssis,三上悠亚,FC2PPV,fsdss,dass,cjod,mizd,ipx,jul,北野未奈,mdb,",
             "冲田杏梨,春菜,miaa,mida,mvsd.naiad,小早川,mmpk,n房间,pakx,pfes,potplayer,",
             "未步奈奈,pred,rctd.rki,royd,same,sone,sps,ssni,stars-,start-,suji,tysf,ure,waaa,ymdd"
         )),
        ("video_blacklist_paths", ""),
        ("remote_port", "8766"),
        ("remote_bind", "127.0.0.1"),
        ("remote_token", ""),
    ];
    pairs.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// 首屏 URL：复刻 main.py::startup_url —— 本地路径 + ?theme=，不用 file://。
pub fn startup_url(layout: &Layout, theme: &str) -> String {
    let theme = match theme.trim().to_lowercase().as_str() {
        "dark" => "dark",
        _ => "light",
    };
    let path = layout.web_dir().join("index.html");
    format!("{}?theme={}", path.to_string_lossy(), theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_priority() {
        let exe = PathBuf::from("D:/app");
        let l = Layout::resolve(false, &exe, "", false);
        assert_eq!(l.db_path(), PathBuf::from("D:/magicvideo/library.db"));
        let l = Layout::resolve(false, &exe, "E:/custom", false);
        assert_eq!(l.db_path(), PathBuf::from("E:/custom/library.db"));
        let l = Layout::resolve(true, &exe, "", true);
        assert_eq!(l.db_path(), PathBuf::from("D:/app/data/library.db"));
    }

    #[test]
    fn defaults_match_python_contract() {
        let d = defaults();
        assert_eq!(d.len(), 39, "必须与 app/config.py::DEFAULTS 逐项对齐");
        assert_eq!(d["poll_interval_sec"], "3");
        assert_eq!(d["poster_columns"], "0");
        assert_eq!(d["remote_port"], "8766");
        assert!(d["video_blacklist"].contains("三上悠亚"));
    }

    #[test]
    fn startup_url_theme() {
        let l = Layout::resolve(false, &PathBuf::from("D:/app"), "", false);
        let url = startup_url(&l, "DARK");
        assert!(url.ends_with("index.html?theme=dark"), "{url}");
        assert!(!url.starts_with("file://"));
    }
}
