//! 路径与默认配置：复刻 app/config.py 的布局解析。
//! 数据目录优先级：MAGIC_VIDEO_DATA_DIR > 绿色版 portable.txt > D:/magicvideo。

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
    fn startup_url_theme() {
        let l = Layout::resolve(false, &PathBuf::from("D:/app"), "", false);
        let url = startup_url(&l, "DARK");
        assert!(url.ends_with("index.html?theme=dark"), "{url}");
        assert!(!url.starts_with("file://"));
    }
}
