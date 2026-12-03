//! 封面本地闭环（任务 56）：磁盘缩略图 + data URI 展示 / 本地协议兼容 / 人工封面落盘 / 清除墓碑。
//! 对应 app/covers.py 与 app/api.py 的 cover_data_uris / set_cover / clear_cover。
//! 网络抓取不在此模块（后续切片）；这里只做本地文件 + DB + 图片处理。

use base64::Engine;
use magic_media::covers;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

#[allow(dead_code)]
const THUMB_MAX_EDGE: u32 = 400;

/// 进程内 data URI 缓存：展示链路改成缩略图 data URI；旧本地协议 URL 函数仅保留兼容。
/// key 带封面文件的 mtime_ns+size，换图后自动失效。
#[allow(dead_code)]
static URI_CACHE: Mutex<Option<std::collections::HashMap<String, String>>> = Mutex::new(None);

#[allow(dead_code)]
fn cache_uri(key: String, uri: String) -> String {
    if let Ok(mut guard) = URI_CACHE.lock() {
        let map = guard.get_or_insert_with(std::collections::HashMap::new);
        map.insert(key, uri.clone());
        if map.len() > 512 { map.clear(); }
    }
    uri
}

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

fn url_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 兼容用的本地协议短 URL：当前 WebView2 不发起这类子资源请求，展示链路不再调用。
/// 曾经设想让封面不再转 base64 过 IPC；实测本机 wry/WebView2 不加载该 URL，故保留但不用。
#[allow(dead_code)]
fn cover_url(name: &str, source: &Path) -> Option<String> {
    let clean = Path::new(name).file_name()?.to_str()?;
    if clean.is_empty() || clean == "." || clean == ".." {
        return None;
    }
    Some(format!("mv://localhost/__cover/{}?v={}", url_escape(clean), sig(source)))
}

/// 兼容用的缩略图本地协议 URL：400px JPEG q80 物化到 data_dir/thumbs。
/// 测试库原图中位数 419KB / p90 793KB，缩略图中位数 28KB / p90 37KB；
/// 当前展示链路改走 thumb_data_uri，本函数仅为旧协议兼容保留。
#[allow(dead_code)]
fn thumb_url(name: &str, source: &Path, data_dir: &Path) -> Option<String> {
    let clean = Path::new(name).file_name()?.to_str()?;
    if clean.is_empty() || clean == "." || clean == ".." {
        return None;
    }
    let signature = sig(source);
    if signature.is_empty() {
        return None;
    }
    let stem = Path::new(clean).file_stem()?.to_str()?;
    let thumb_name = format!("{stem}-{signature}.jpg");
    let thumb_dir = data_dir.join("thumbs");
    let target = thumb_dir.join(&thumb_name);
    if std::fs::metadata(&target).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(format!("mv://localhost/__thumb/{}?v={}", url_escape(&thumb_name), signature));
    }
    let bytes = std::fs::read(source).ok()?;
    if !validate_image_bytes(&bytes).0 {
        return None;
    }
    let img = image::load_from_memory(&bytes).ok()?;
    let thumb = img.thumbnail(THUMB_MAX_EDGE, THUMB_MAX_EDGE);
    let mut buf = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
    let rgb = if thumb.color().has_alpha() {
        image::DynamicImage::ImageRgba8(thumb.to_rgba8())
    } else {
        thumb
    };
    encoder.encode_image(&rgb.to_rgb8()).ok()?;
    std::fs::create_dir_all(&thumb_dir).ok()?;
    let part = thumb_dir.join(format!("{thumb_name}.part"));
    std::fs::write(&part, &buf).ok()?;
    std::fs::rename(&part, &target).ok()?;
    Some(format!("mv://localhost/__thumb/{}?v={}", url_escape(&thumb_name), signature))
}

/// 生成并复用 400px JPEG q80 磁盘缩略图，返回 (原图绝对路径, mtime 指纹, 缩略图路径)。
/// 展示链路优先用 thumb_http_url；data URI 只作为无本地 HTTP 时的兼容回退。
fn ensure_thumb_file(name: &str, source: &Path, cover_dir: &Path, data_dir: &Path)
    -> Result<(PathBuf, String, PathBuf), String> {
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
    if std::fs::metadata(&target).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok((resolved, sig, target));
    }
    // 封面缓存文件名统一是 .jpg，但内容可能是 PNG / WebP（抓取来源各异）。
    // image::open 按扩展名选解码器会把 PNG 误判成 JPEG（"Illegal start bytes:8950"），
    // 必须读字节按魔数识别，否则这类封面永远生成不出缩略图 → 界面全是占位图。
    let bytes = std::fs::read(&resolved).map_err(|e| format!("无法读取封面：{e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("无法读取封面：{e}"))?;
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
    Ok((resolved, sig, target))
}

/// 展示链路首选：进程内本地 HTTP 回环服务的短 URL。
/// WebView 原生并行加载图片，短 URL 过 IPC；不再把 MB 级 base64 塞进 JS 线程。
pub fn thumb_http_url(
    name: &str,
    source: &Path,
    cover_dir: &Path,
    data_dir: &Path,
    base_url: &str,
) -> Result<String, String> {
    let (_, sig, target) = ensure_thumb_file(name, source, cover_dir, data_dir)?;
    let thumb_name = target.file_name().and_then(|s| s.to_str())
        .ok_or_else(|| "缩略图文件名无效".to_string())?;
    Ok(format!("{}/__thumb/{}?v={}", base_url.trim_end_matches('/'), url_escape(thumb_name), sig))
}

/// 兼容回退：无本地 HTTP 时用缩略图 data URI（只编码 400px JPEG，不编码原图）。
pub fn thumb_data_uri(name: &str, source: &Path, cover_dir: &Path, data_dir: &Path) -> Result<String, String> {
    let (resolved, sig, target) = ensure_thumb_file(name, source, cover_dir, data_dir)?;
    let cache_key = format!("{}|{}", resolved.to_string_lossy(), sig);
    if let Ok(guard) = URI_CACHE.lock() {
        if let Some(uri) = guard.as_ref().and_then(|m| m.get(&cache_key)) {
            return Ok(uri.clone());
        }
    }
    let bytes = std::fs::read(&target).map_err(|e| format!("无法读取缩略图：{e}"))?;
    let uri = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
    Ok(cache_uri(cache_key, uri))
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

/// cover_data_uris(titles) → {title: 本地图片 URL}（键契约沿用 api.py::cover_data_uris）。
///
/// 前端 coverUris() 用「调用方传入的作品名」作 key 回查（卡片 data-title / 剧集墙
/// work_key / 看过的列表 key 都是原始标题），因此这里必须以 title 为键。
/// 曾错用文件名（缓存文件名 hash.jpg）作键，导致封面全部生成成功却永远显示占位图。
/// 同一张封面被多个标题命中时，缩略图仍只生成一次（按文件名去重缓存）。
pub fn data_uris(titles: &[String], db_path: &str, cover_dir: &Path, assets_dir: &Path, data_dir: &Path, base_url: &str) -> Value {
    let mut out = Map::new();
    let cleared = cleared_set(db_path);
    let mut cache: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();

    // 对齐 Python covers.all_cover_entries()：subjects 里已落库的封面（按中文名 /
    // 原名哈希）必须是候选来源。卡片标题往往是"中文名 + 发布组串"的分组 label，
    // 单纯 local_cover(title) 按标题哈希永远找不到，这正是封面全变占位图的原因。
    let mut entries: Vec<(String, String)> = Vec::new();
    for row in magic_db::rows(db_path,
        "SELECT COALESCE(NULLIF(TRIM(title_cn),''), NULLIF(TRIM(title_orig),'')) AS title, \
         cover_local FROM subjects WHERE COALESCE(cover_local,'')<>'' \
         ORDER BY (source='manual') DESC, id DESC", &[]).unwrap_or_default() {
        let title = row.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let name = row.get("cover_local").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !title.is_empty() && !name.is_empty() { entries.push((title, name)); }
    }
    let index_path = assets_dir.join("index.json");
    if let Ok(text) = std::fs::read_to_string(&index_path) {
        if let Ok(doc) = serde_json::from_str::<Value>(&text) {
            if let Some(list) = doc.get("covers").and_then(|v| v.as_array()) {
                for item in list {
                    let name = item.get("file").and_then(|v| v.as_str()).unwrap_or("");
                    if name.is_empty() { continue; }
                    let mut names: Vec<String> = item.get("title")
                        .and_then(|v| v.as_str()).map(|s| vec![s.to_string()]).unwrap_or_default();
                    if let Some(aliases) = item.get("aliases").and_then(|v| v.as_array()) {
                        names.extend(aliases.iter().filter_map(|v| v.as_str().map(str::to_string)));
                    }
                    for title in names.into_iter().filter(|s| !s.is_empty()) {
                        entries.push((title, name.to_string()));
                    }
                }
            }
        }
    }
    let idx = covers::cover_index(&entries);
    let file_ok = |name: &str| cover_dir.join(name).is_file() || assets_dir.join(name).is_file();
    let pairs: Vec<(String, Vec<String>)> = titles.iter()
        .map(|t| (t.clone(), vec![t.clone()])).collect();
    let mut resolved = covers::resolve_cover_exact(&pairs, &entries, Some(&idx), &file_ok);

    // 模糊兜底（对齐 Python resolve_cover_many）：卡片标题常是"中文名 + 发布组串"，
    // 精确索引无法命中 subjects 的纯中文名；带季记录不参与，避免张冠李戴。
    let fuzzy: Vec<(String, String, String, bool)> = entries.iter()
        .filter(|(_, name)| file_ok(name))
        .map(|(title, name)| {
            let norm = covers::norm_key(title);
            let base = covers::norm_key(&strip_season(title));
            let short = norm.chars().count() <= 2;
            (norm, base, name.clone(), short)
        })
        .filter(|(norm, _, _, _)| !norm.is_empty())
        .collect();
    for title in titles {
        if resolved.contains_key(title) { continue; }
        let a = covers::norm_key(title);
        if a.is_empty() { continue; }
        let a_base = covers::norm_key(&strip_season(title));
        let a_short = a.chars().count() <= 2;
        for (norm, base, name, norm_short) in &fuzzy {
            let equal = a == *norm || (!a_base.is_empty() && a_base == *base);
            let contained = !a_short && !*norm_short
                && (a.contains(norm.as_str()) || norm.contains(a.as_str()));
            if equal || contained { resolved.insert(title.clone(), name.clone()); break; }
        }
    }

    for title in titles {
        let key = title.trim();
        if key.is_empty() { continue; }
        // 先按标题哈希（本机已缓存的图），再退到 subjects/资产索引解析出的文件名
        let name = {
            let direct = local_cover(title, cover_dir, assets_dir);
            if !direct.is_empty() { direct }
            else { resolved.get(title).cloned().unwrap_or_default() }
        };
        if name.is_empty() { continue; }
        // 墓碑：manual_marker 命中则跳过（清除后不被公共资产复活）
        let marker = covers::manual_marker(title);
        if cleared.contains(&marker) { continue; }
        // 缩略图只接受 cover_dir 内文件；资产图先单向物化过去，绝不回写安装目录
        if !cover_dir.join(&name).is_file() && assets_dir.join(&name).is_file() {
            let _ = std::fs::create_dir_all(cover_dir);
            let part = cover_dir.join(format!("{name}.part"));
            if std::fs::copy(assets_dir.join(&name), &part).is_ok() {
                let _ = std::fs::rename(&part, cover_dir.join(&name));
            }
        }
        let uri = cache.entry(name.clone()).or_insert_with(|| {
            let source = cover_dir.join(&name);
            if base_url.trim().is_empty() {
                thumb_data_uri(&name, &source, cover_dir, data_dir).ok()
            } else {
                thumb_http_url(&name, &source, cover_dir, data_dir, base_url).ok()
            }
        });
        if let Some(u) = uri { out.insert(title.clone(), Value::String(u.clone())); }
    }
    Value::Object(out)
}

/// 去掉季标记后缀，用于模糊匹配时对齐「作品名」与「作品名 第2季」。
fn strip_season(title: &str) -> String {
    let t = title.trim();
    for marker in ["第", "Season", "season"] {
        if let Some(pos) = t.find(marker) {
            if pos > 0 { return t[..pos].trim().to_string(); }
        }
    }
    t.to_string()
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
