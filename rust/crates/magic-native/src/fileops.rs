//! 本地文件安全校验的纯逻辑层：对应 app/file_ops.py 的 is_safe_video_path /
//! is_safe_directory。回收站 SHFileOperationW 是真机切片，这里只做零副作用的判定。
use std::path::Path;

pub const VIDEO_EXTS: &[&str] = &[
    ".mkv", ".mp4", ".avi", ".m4v", ".mov", ".wmv", ".flv", ".ts",
    ".m2ts", ".webm", ".rmvb", ".rm", ".mpg", ".mpeg", ".vob", ".3gp",
];

pub const BLOCKED_PARTS: &[&str] = &[
    "windows", "system32", "syswow64", "program files", "program files (x86)",
    "$recycle.bin", "system volume information", "boot", "efi", "recovery",
];

/// 路径分段是否命中系统目录黑名单（大小写不敏感）。
/// 统一把分隔符换成 '/' 再切分，跨平台一致。
fn has_blocked_part(path: &str) -> bool {
    path.split(|c| c == '/' || c == '\\')
        .any(|part| BLOCKED_PARTS.contains(&part.to_lowercase().as_str()))
}

/// 能否作为「人工删除」目标：绝对路径 + 视频后缀 + 非系统目录。不访问磁盘。
/// 返回 (是否安全, 原因)。
pub fn is_safe_video_path(path: Option<&str>) -> (bool, String) {
    let text = path.unwrap_or("").trim();
    if text.is_empty() {
        return (false, "路径为空".to_string());
    }
    let p = Path::new(text);
    if !p.is_absolute() {
        return (false, "路径不是绝对路径".to_string());
    }
    let suffix = p.extension().and_then(|e| e.to_str()).map(|e| format!(".{}", e.to_lowercase())).unwrap_or_default();
    if !VIDEO_EXTS.contains(&suffix.as_str()) {
        return (false, "不是受支持的视频文件".to_string());
    }
    if has_blocked_part(text) {
        return (false, "路径位于系统目录，已拒绝".to_string());
    }
    (true, String::new())
}

/// 目录安全性判定。exists 由调用方注入（Python 侧 patch Path.resolve/is_dir），
/// 本函数只做绝对路径 + 系统目录黑名单 + roots 包含关系判定。
/// roots 为 None/空表示不限制扫描根。
pub fn is_safe_directory(path: Option<&str>, roots: &[String], exists: bool) -> (bool, String) {
    let text = path.unwrap_or("").trim();
    if text.is_empty() {
        return (false, "路径为空".to_string());
    }
    let p = Path::new(text);
    if !p.is_absolute() {
        return (false, "路径不是绝对路径".to_string());
    }
    if has_blocked_part(text) {
        return (false, "路径位于系统目录，已拒绝".to_string());
    }
    if !exists {
        return (false, "目录不存在或已被移动".to_string());
    }
    let allowed: Vec<&String> = roots.iter().filter(|r| !r.trim().is_empty()).collect();
    if !allowed.is_empty() {
        let norm = |s: &str| s.trim_end_matches('/').trim_end_matches('\\').to_lowercase();
        let target = norm(text);
        let inside = allowed.iter().any(|root| {
            let r = norm(root);
            target == r
                || target.starts_with(&format!("{}/", r))
                || target.starts_with(&format!("{}\\", r))
        });
        if !inside {
            return (false, "目录不在已添加的扫描目录内，已拒绝".to_string());
        }
    }
    (true, String::new())
}
