//! 封面本地闭环（任务 56）：data URI / 缩略图缓存 / 人工封面落盘 / 清除墓碑。
//! 对应 app/covers.py 与 app/api.py 的 cover_data_uris / set_cover / clear_cover。
//! 网络抓取不在此模块（后续切片）；这里只做本地文件 + DB + 图片处理。

use base64::Engine;
use magic_media::covers;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const THUMB_MAX_EDGE: u32 = 400;

/// 校验图片字节魔数与大小（对齐 covers.validate_image_bytes）。
pub fn validate_image_bytes(data: &[u8]) -> (bool, String) {
    if data.is_empty() || data.len() < 512 {
        return (false, "图片太小或为空".to_string());
    }
    if data.len() > 3 * 1024 * 1024 {
        return (false, "图片超过 3 MB 上限".to_string());
    }
    let magic_ok = data.starts_with(&[0xff, 0xd8, 0xff])
        || data.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
        || data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")
        || (data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP")
        || data.starts_with(b"BM");
    if magic_ok {
        (true, String::new())
    } else {
        (false, "不是有效的图片文件（仅支持 JPG/PNG/WebP/GIF/BMP）".to_string())
    }
}

fn sig(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(m) => {
            let ns = m.modified().ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            format!("{}-{}", ns, m.len())
        }
        Err(_) => String::new(),
    }
}

/// 缩略图 data URI：命中 mtime_ns+size 缓存则复用，否则 LANCZOS3 缩到 400px + JPEG q80。
pub fn thumb_data_uri(name: &str, source: &Path, cover_dir: &Path, data_dir: &Path) -> Result<String, String> {
    // 防越界：只允许 cover_dir 内文件。
    let resolved = source.canonicalize().map_err(|_| "封面文件不可用".to_string())?;
    let root = cover_dir.canonicalize().map_err(|_| "封面目录不可用".to_string())?;
    if !resolved.starts_with(&root) {
        return Err("封面路径越界".to_string());
    }
    let sig = sig(&resolved);
    let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let thumb_dir = data_dir.join("thumbs");
    let target = thumb_dir.join(format!("{}-{}.jpg", stem, sig));
    if let Ok(bytes) = std::fs::read(&target) {
        if !bytes.is_empty() {
            return Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)));
        }
    }
    let img = image::open(&resolved).map_err(|e| format!("无法读取封面：{e}"))?;
    let thumb = img.thumbnail(THUMB_MAX_EDGE, THUMB_MAX_EDGE);
    std::fs::create_dir_all(&thumb_dir).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
    let rgb = if thumb.color().has_alpha() { image::DynamicImage::ImageRgba8(thumb.to_rgba8()) } else { thumb };
    encoder.encode_image(&rgb.to_rgb8()).map_err(|e| e.to_string())?;
    // 原子写
    let part = target.with_extension("jpg.part");
    std::fs::write(&part, &buf).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
    Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&buf)))
}

/// 本机封面查找：season_key → cover_key → 原串，取第一个存在且 >512B 的 .name。
pub fn local_cover(title: &str, cover_dir: &Path, assets_dir: &Path) -> String {
    let candidates = [covers::season_key(title), covers::cover_key(title), title.trim().to_string()];
    for key in candidates {
        if key.is_empty() { continue; }
        let name = covers::cache_filename(&key);
        let p = cover_dir.join(&name);
        if std::fs::metadata(&p).map(|m| m.len() > 512).unwrap_or(false) {
            return name;
        }
        // 随包资产单向物化（只读安装目录）
        let asset = assets_dir.join(&name);
        if std::fs::metadata(&asset).map(|m| m.len() > 512).unwrap_or(false) {
            let part = cover_dir.join(format!("{}.part", name));
            let _ = std::fs::create_dir_all(cover_dir);
            if std::fs::copy(&asset, &part).map(|_| ()).is_ok() {
                let _ = std::fs::rename(&part, cover_dir.join(&name));
                return name;
            }
        }
    }
    String::new()
}

/// 读取 cover_cleared 墓碑集合。
pub fn cleared_set(db_path: &str) -> std::collections::HashSet<String> {
    let raw = magic_db::get_setting(db_path, "cover_cleared", None, &std::collections::HashMap::new())
        .ok().flatten().unwrap_or_default();
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default().into_iter().collect()
}

/// 写墓碑（true=加，false=解除），排序去重。
pub fn mark_cleared(db_path: &str, key: &str, cleared: bool) {
    let mut set = cleared_set(db_path);
    if cleared { set.insert(key.to_string()); } else { set.remove(key); }
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort();
    let _ = magic_db::set_setting(db_path, "cover_cleared", &serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()));
}

/// cover_data_uris(titles) → {name: data_uri}（对齐 api.cover_data_uris）。
pub fn data_uris(titles: &[String], db_path: &str, cover_dir: &Path, assets_dir: &Path, data_dir: &Path) -> Value {
    let mut out = Map::new();
    let cleared = cleared_set(db_path);
    let mut cache: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    for title in titles {
        let name = local_cover(title, cover_dir, assets_dir);
        if name.is_empty() { continue; }
        // 墓碑：manual_marker 命中则跳过（清除后不被公共资产复活）
        let marker = covers::manual_marker(title);
        if cleared.contains(&marker) { continue; }
        let uri = cache.entry(name.clone()).or_insert_with(|| {
            thumb_data_uri(&name, &cover_dir.join(&name), cover_dir, data_dir).ok()
        });
        if let Some(u) = uri { out.insert(name.clone(), Value::String(u.clone())); }
    }
    Value::Object(out)
}

/// 解析 data URI 为 (mime, bytes)。
pub fn parse_data_uri(s: &str) -> Result<Vec<u8>, String> {
    let b64 = s.strip_prefix("data:image/").and_then(|rest| rest.split_once(',').map(|(_, b)| b))
        .ok_or_else(|| "不是有效的 data URI".to_string())?;
    base64::engine::general_purpose::STANDARD.decode(b64)
        .map_err(|e| format!("base64 解码失败：{e}"))
}

/// 解析本地图片路径为 bytes（set_cover 的 image 参数可能是路径）。
pub fn read_image_arg(arg: &str) -> Result<Vec<u8>, String> {
    if arg.starts_with("data:") { return parse_data_uri(arg); }
    let p = PathBuf::from(arg);
    if p.is_file() { std::fs::read(&p).map_err(|e| e.to_string()) } else { Err("图片文件不存在".to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate() {
        let mut jpg = vec![0u8; 600];
        jpg[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        assert_eq!(validate_image_bytes(&jpg).0, true);
        assert_eq!(validate_image_bytes(&[1u8; 100]).0, false);
        let mut webp = vec![0u8; 600];
        webp[..4].copy_from_slice(b"RIFF");
        webp[8..12].copy_from_slice(b"WEBP");
        assert_eq!(validate_image_bytes(&webp).0, true);
    }

    #[test]
    fn data_uri_parse() {
        let raw = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 600]);
        let uri = format!("data:image/jpeg;base64,{raw}");
        assert_eq!(parse_data_uri(&uri).unwrap().len(), 600);
    }
}
