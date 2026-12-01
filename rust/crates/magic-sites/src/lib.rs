//! 站点解析层（任务 56）：AGE 动漫 / Seeduck 的 HTML 解析，唯一解析层。
//! 对齐 app/sites.py，供 covers 抓取与 websearch 共用；不含网络请求。

use fancy_regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

macro_rules! static_re {
    ($name:ident, $pat:expr) => {
        #[allow(non_snake_case)]
        fn $name() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| Regex::new($pat).expect(concat!("regex ", stringify!($name))))
        }
    };
}

static_re!(BLOCK_RE, r#"(?s)<div class="card cata_video_item\b.*?(?=<div class="card cata_video_item\b|\z)"#);
static_re!(TITLE_RE, r#"(?s)<a\b[^>]*title="([^"]+)""#);
static_re!(ORIG_RE, r#"data-original="([^"]+)""#);
static_re!(SRC_RE, r#"class="video_thumbs[^"]*"\s+src="([^"]+)""#);
static_re!(AGE_HREF_RE, r#"(?s)<a\b[^>]*href="([^"]+)"[^>]*class="[^"]*d-block[^"]*"[^>]*title="([^"]+)""#);
static_re!(AGE_STATUS_RE, r#"<span class="video_play_status[^"]*">([^<]*)</span>"#);
static_re!(SEED_ITEM_RE, r#"(?s)<a\b[^>]*class="image"[^>]*>.*?(?=<a\b[^>]*class="image"|\z)"#);
static_re!(SEED_IMG_RE, r#"(?s)<img[^>]+src="([^"]+)""#);
static_re!(SEED_H2_RE, r#"(?s)<h2>(.*?)</h2>"#);
static_re!(SEED_HREF_RE, r#"<a\b[^>]*class="image"[^>]*href="([^"]*)""#);
static_re!(SEED_META_RE, r#"<li>\s*([0-9]{4}\s*/[^<]{0,120})</li>"#);
static_re!(SEED_LEGACY_RE, r#"(?s)<a[^>]+title="([^"]+)"[^>]*class="image"[^>]*>\s*<img[^>]+src="([^"]+)""#);
static_re!(TAG_RE, r#"<[^>]+>"#);
static_re!(BAIDU_PROXY_RE, r#"(?i)^https?://gimg\d*\.baidu\.com/"#);
static_re!(SRC_PARAM_RE, r#"[?&]src=([^&]+)"#);

pub const SOURCE_LABELS: &[(&str, &str)] = &[("agedm", "AGE动漫"), ("seeduck", "Seeduck")];
pub const SOURCE_HOSTS: &[(&str, &str)] = &[("agedm", "https://www.agedm.io"), ("seeduck", "https://seeduck.cc")];

fn host_of(source: &str) -> &'static str {
    SOURCE_HOSTS.iter().find(|(k, _)| *k == source).map(|(_, v)| *v).unwrap_or("")
}
pub fn source_label(source: &str) -> &'static str {
    SOURCE_LABELS.iter().find(|(k, _)| *k == source).map(|(_, v)| *v).unwrap_or("")
}

/// Python html.unescape 的常用子集（含数字实体与常见命名实体）。
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = text[i + 1..].find(';') {
                let entity = &text[i + 1..i + 1 + semi];
                if let Some(decoded) = decode_entity(entity) {
                    out.push_str(&decoded);
                    i += 1 + semi + 1;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.trim().to_string()
}

fn decode_entity(e: &str) -> Option<String> {
    if let Some(hex) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(|c| c.to_string());
    }
    if let Some(dec) = e.strip_prefix('#') {
        return dec.parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string());
    }
    let s = match e {
        "amp" | "AMP" => "&",
        "lt" | "LT" => "<",
        "gt" | "GT" => ">",
        "quot" | "QUOT" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00a0}",
        "copy" => "©",
        "reg" => "®",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        _ => return None,
    };
    Some(s.to_string())
}

/// 去标签 + 去 `#` + 反转义（对齐 clean_title）。
pub fn clean_title(text: &str) -> String {
    let no_tag = TAG_RE().replace_all(text, "").into_owned();
    unescape(&no_tag).replace('#', "").trim().to_string()
}

/// 相对链接补全；http→https（对齐 absolute_url）。
pub fn absolute_url(source: &str, href: &str) -> String {
    let text = unescape(href);
    if text.is_empty() { return String::new(); }
    if text.starts_with("//") { return format!("https:{text}"); }
    if let Some(rest) = text.strip_prefix("http://") { return format!("https://{rest}"); }
    if text.starts_with("https://") { return text; }
    if text.starts_with('/') { return format!("{}{}", host_of(source), text); }
    String::new()
}

/// urllib.parse.quote(s, safe='')
pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// urlencode({"query": kw})：quote_plus
pub fn quote_plus(s: &str) -> String {
    percent_encode(s).replace("%20", "+")
}

pub fn search_url(source: &str, keyword: &str) -> String {
    let kw = keyword.trim();
    if source == "agedm" {
        format!("https://www.agedm.io/search?query={}", quote_plus(kw))
    } else {
        format!("https://seeduck.cc/s/{}/", percent_encode(kw))
    }
}

fn finditer_all(re: &Regex, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for m in re.find_iter(text) {
        if let Ok(m) = m { out.push(m.as_str().to_string()); }
    }
    out
}

fn findall1(re: &Regex, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for caps in re.captures_iter(text) {
        if let Ok(caps) = caps {
            if let Some(m) = caps.get(1) { out.push(m.as_str().to_string()); }
        }
    }
    out
}

fn dedup(urls: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    urls.into_iter().filter(|u| seen.insert(u.clone())).collect()
}

pub fn blocks(body: &str) -> Vec<String> { finditer_all(&BLOCK_RE(), body) }

pub fn image_urls(block: &str) -> Vec<String> {
    let mut urls: Vec<String> = findall1(&ORIG_RE(), block).into_iter()
        .chain(findall1(&SRC_RE(), block)).map(|u| unescape(&u)).collect();
    urls.retain(|u| u.starts_with("http"));
    dedup(urls)
}

/// 只取 data-original 的真实封面，百度代理优先解出 CDN 直连。
pub fn age_candidates(block: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in findall1(&ORIG_RE(), block) {
        let url = unescape(&raw);
        if let Some(m) = SRC_PARAM_RE().captures(&url).ok().flatten().and_then(|c| c.get(1)) {
            if BAIDU_PROXY_RE().is_match(&url).unwrap_or(false) {
                let origin = percent_decode(m.as_str());
                if origin.starts_with("http") && (origin.contains("cdn.aqdstatic.com")) {
                    out.push(origin);
                }
            }
        }
        if url.starts_with("http") { out.push(url); }
    }
    dedup(out)
}

/// urllib.parse.unquote：%XX → 字节 → UTF-8
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn age_entries(body: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for block in blocks(body) {
        let titles = findall1(&TITLE_RE(), &block);
        if titles.is_empty() { continue; }
        let links: Vec<(String, String)> = AGE_HREF_RE().captures_iter(&block)
            .filter_map(|c| c.ok())
            .filter_map(|c| Some((c.get(1)?.as_str().to_string(), c.get(2)?.as_str().to_string())))
            .collect();
        let href = links.first().map(|(h, _)| h.clone()).unwrap_or_default();
        let raw_title = unescape(&titles[0]);
        if raw_title.is_empty() { continue; }
        let url = absolute_url("agedm", &href);
        let status = AGE_STATUS_RE().captures(&block).ok().flatten()
            .and_then(|c| c.get(1).map(|m| unescape(m.as_str()))).unwrap_or_default();
        let key = format!("{}|{}", raw_title, url);
        if !seen.insert(key) { continue; }
        let mut m = Map::new();
        m.insert("title".into(), json!(raw_title));
        m.insert("href".into(), json!(href));
        m.insert("url".into(), json!(url));
        m.insert("status".into(), json!(status));
        m.insert("images".into(), json!(image_urls(&block)));
        m.insert("covers".into(), json!(age_candidates(&block)));
        out.push(Value::Object(m));
    }
    out
}

pub fn seeduck_entries(body: &str, require_image: bool, legacy: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for chunk in finditer_all(&SEED_ITEM_RE(), body) {
        let images: Vec<String> = findall1(&SEED_IMG_RE(), &chunk).into_iter()
            .map(|u| unescape(&u)).filter(|u| u.starts_with("http")).collect();
        if require_image && images.is_empty() { continue; }
        let heading = SEED_H2_RE().captures(&chunk).ok().flatten()
            .and_then(|c| c.get(1).map(|m| clean_title(m.as_str())));
        let title = match heading {
            Some(t) if !t.is_empty() => t,
            _ => findall1(&TITLE_RE(), &chunk).first().map(|t| unescape(t)).unwrap_or_default(),
        };
        if title.is_empty() { continue; }
        let href_m = SEED_HREF_RE().captures(&chunk).ok().flatten().and_then(|c| c.get(1).map(|m| m.as_str().to_string()));
        let href = href_m.clone().unwrap_or_default();
        let url = href_m.map(|h| absolute_url("seeduck", &h)).unwrap_or_default();
        let key = format!("{}|{}", title, url);
        if !seen.insert(key) { continue; }
        let meta = SEED_META_RE().captures(&chunk).ok().flatten()
            .and_then(|c| c.get(1).map(|m| clean_title(m.as_str()))).unwrap_or_default();
        let mut m = Map::new();
        m.insert("title".into(), json!(title));
        m.insert("href".into(), json!(href));
        m.insert("url".into(), json!(url));
        m.insert("meta".into(), json!(meta));
        m.insert("images".into(), json!(images.clone()));
        m.insert("covers".into(), json!(images.first().cloned().into_iter().collect::<Vec<_>>()));
        out.push(Value::Object(m));
    }
    if !out.is_empty() || !legacy { return out; }
    for caps in SEED_LEGACY_RE().captures_iter(body).filter_map(|c| c.ok()) {
        let (name, url) = match (caps.get(1), caps.get(2)) {
            (Some(n), Some(u)) => (unescape(n.as_str()), unescape(u.as_str())),
            _ => continue,
        };
        if !url.starts_with("http") { continue; }
        let key = format!("{}|{}", name, url);
        if name.is_empty() || !seen.insert(key) { continue; }
        let mut m = Map::new();
        m.insert("title".into(), json!(name));
        m.insert("href".into(), json!(""));
        m.insert("url".into(), json!(""));
        m.insert("meta".into(), json!(""));
        m.insert("images".into(), json!(vec![url.clone()]));
        m.insert("covers".into(), json!(vec![url]));
        out.push(Value::Object(m));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_basics() {
        assert_eq!(unescape("&amp;lt;&#39;&nbsp;x "), "&lt;'\u{a0}x");
        assert_eq!(unescape("&#x4E2D;&#25991;"), "中文");
        assert_eq!(clean_title("<b>A#B</b> &amp; C"), "AB & C");
    }

    #[test]
    fn url_helpers() {
        assert_eq!(absolute_url("agedm", "/detail/123"), "https://www.agedm.io/detail/123");
        assert_eq!(absolute_url("seeduck", "//cdn.x/a.jpg"), "https://cdn.x/a.jpg");
        assert_eq!(search_url("agedm", "葬送 芙莉莲"), "https://www.agedm.io/search?query=%E8%91%AC%E9%80%81+%E8%8A%99%E8%8E%89%E8%8E%B2");
    }

    #[test]
    fn parse_age() {
        let body = r#"<div class="card cata_video_item"><a href="/v/1" class="d-block" title="葬送的芙莉莲"><img class="video_thumbs" src="holder.jpg" data-original="https://cdn.aqdstatic.com/a.jpg"></a><span class="video_play_status">第10集(完结)</span></div>"#;
        let entries = age_entries(body);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["title"], "葬送的芙莉莲");
        assert_eq!(entries[0]["url"], "https://www.agedm.io/v/1");
        assert_eq!(entries[0]["status"], "第10集(完结)");
        assert_eq!(entries[0]["covers"][0], "https://cdn.aqdstatic.com/a.jpg");
    }
}
