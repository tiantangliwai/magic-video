//! library_tree 的字符串/行级纯函数：标题归一化、季集提取、文件夹标签。
use fancy_regex::Regex;
use magic_core::util::{nfkc, py_int};
use std::sync::LazyLock;

use crate::model::Row;

const CN_DIGITS: &[(&str, i64)] = &[
    ("一",1),("二",2),("三",3),("四",4),("五",5),("六",6),("七",7),("八",8),("九",9),("十",10),
];

static SEASON_MARK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\b(?:season|series)\s*\d{1,2}\b|\b\d{1,2}(?:st|nd|rd|th)\s+season\b|第\s*[0-9一二三四五六七八九十]{1,3}\s*[季期]|(?<![A-Za-z0-9])S\s*\d{1,2}(?![A-Za-z0-9])").unwrap());
static SEASON_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| vec![
    Regex::new(r"(?i)\b(?:season|series)\s*(\d{1,2})\b").unwrap(),
    Regex::new(r"(?i)\b(\d{1,2})(?:st|nd|rd|th)\s+season\b").unwrap(),
    Regex::new(r"第\s*([0-9一二三四五六七八九十]{1,3})\s*[季期]").unwrap(),
    Regex::new(r"(?i)(?<![A-Za-z0-9])S(\d{1,2})(?![A-Za-z0-9])").unwrap(),
]);
static PUNCT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r#"[\[\]（）()【】{}._\-–—+~:：,，、!！?？'"]+"#).unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static CN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[一二三四五六七八九十]+").unwrap());
static DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
static WWW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)www\.[a-z0-9.\-]+").unwrap());
static DECIMAL_DOT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<=\d)\.(?=\d)").unwrap());
static YEAR_PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((?:19|20)\d{2}\)").unwrap());
static YEAR_BARE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(19|20)\d{2}\b").unwrap());
static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{1,3}\s*[-~+]\s*\d{1,3}\b").unwrap());
static EPISODE_BRACKET_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\d{1,3})\]").unwrap());
static FOLDER_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r#"[\[\]（）()【】{}._\-–—+~:：,，、!！?？'"@]+"#).unwrap());
static BRACKET_CAPTURE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\[\]]*)\]").unwrap());
static CJK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\u4e00-\u9fff]").unwrap());
static LATIN3_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]{3,}").unwrap());
static EXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\.(mkv|mp4|avi|ts|rmvb|mov|wmv|flv|m2ts)\b").unwrap());
static NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\d\W_]+").unwrap());
static SIZE_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)^\d+(?:\.\d+)?\s*[kmgtp]b?i?t?e?s?$").unwrap());
static RANGE_ANY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{1,3}\s*[-~+]\s*\d{1,3}").unwrap());
static SITE_NOISE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)高清剧集网|剧集网|动漫网|字幕组|字幕社|www\.|\.com|\.cn|bthdtv|17bt").unwrap());
static CJK_NOISE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"字幕|简体|繁体|内嵌|外挂|全集|完结|合集|特典|映像|剧集网|高清|第\s*[0-9一二三四五六七八九十]+\s*[季期话集]|\d+\s*集").unwrap());
static NOISE_WORDS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\b(?:hd-?1080[pi]|hd-?720[pi]|1080[pi]|720[pi]|2160[pi]|4k|bdrip|bluray|web-?dl|web-?rip|hevc|x264|x265|h\.?264|h\.?265|aac|flac|dts|chs|cht|jpn|chd|10bit|8bit|mkv|mp4|hdr|opus|tv|bd|dvd|zero|zerotv|ita|eng|ac3|5\.1|yts\.?ag|www)\b|bt世界网|全\s*\d*\s*集|中文字幕|简体|繁体|内嵌|外挂|字幕|特典|映像|合集|完结|第\s*[0-9一二三四五六七八九十]{1,3}\s*[季期]").unwrap());

const TECH_WORDS: &[&str] = &[
    "1080","720","2160","4k","bdrip","bluray","web-dl","web-rip","webrip","hevc","x264","x265",
    "h264","h265","aac","flac","dts","chs","cht","jpn","chd","hd1080p","hd720p","10bit","8bit",
    "opus","mkv","mp4","hdr","yts","zerotv","zero",
    "bphdtv","pthdtv","bthdtv","bt世界网","17bt","www","com","cn","net","bt",
    "全集","集完结","中文字幕","字幕","简体","繁体","外挂","内嵌","国配","特典","映像","合集",
    "完结","简","繁","tv","bd","dvd","sp","pv","ova",
];
const GENERIC_FOLDERS: &[&str] = &[
    "pv","sp","sp1","sp2","subs","sub","cd","cd1","cd2","extras","extra","ova","special",
    "specials","season","data","video","videos","movie","movies","anime","download","downloads",
    "torrents","temp","tmp","new","1","2","3","特典","映像","全集","视频","电影","动漫","剧集","新建文件夹",
];

fn cn_digit(c: &str) -> Option<i64> {
    CN_DIGITS.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)
}

pub fn norm_title(text: Option<&str>) -> String {
    let s = nfkc(text.unwrap_or("")).trim().to_lowercase();
    let s = SEASON_MARK_RE.replace_all(&s, " ").to_string();
    let s = PUNCT_RE.replace_all(&s, " ").to_string();
    WS_RE.replace_all(&s, " ").trim().to_string()
}

pub fn py_int_opt(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) if s.is_empty() => None,
        v => {
            let s = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => if *b { "1".into() } else { "0".into() },
                _ => return None,
            };
            py_int(&s).filter(|n| *n >= 0)
        }
    }
}

pub fn path_parts(path: Option<&str>) -> Vec<String> {
    let text = path.unwrap_or("").replace('\\', "/");
    let mut parts: Vec<String> = text.split('/').filter(|p| !p.is_empty()).map(|s| s.to_string()).collect();
    if text.starts_with('/') {
        parts.insert(0, "/".to_string());
    }
    parts
}

pub fn season_number(token: &str) -> Option<i64> {
    if let Some(m) = DIGITS_RE.captures(token).ok().flatten() {
        return py_int(m.get(0).unwrap().as_str());
    }
    let m = CN_RE.captures(token).ok().flatten()?;
    let t = m.get(0).unwrap().as_str();
    if t == "十" { return Some(10); }
    if t.starts_with('十') {
        return Some(10 + cn_digit(&t['十'.len_utf8()..]).unwrap_or(0));
    }
    if t.ends_with('十') {
        return Some(cn_digit(&t[..t.len() - '十'.len_utf8()]).unwrap_or(0) * 10);
    }
    cn_digit(t)
}

pub fn season_from_text(text: Option<&str>) -> Option<i64> {
    let s = text.unwrap_or("");
    for pattern in SEASON_PATTERNS.iter() {
        if let Some(m) = pattern.captures(s).ok().flatten() {
            if let Some(n) = season_number(m.get(1).unwrap().as_str()) {
                return Some(n);
            }
        }
    }
    None
}

pub fn is_generic_folder(name: Option<&str>) -> bool {
    let low = name.unwrap_or("").trim().to_lowercase();
    if low.is_empty() || GENERIC_FOLDERS.contains(&low.as_str()) { return true; }
    fullmatch(&SEASON_MARK_RE, &low)
}

pub fn is_tech_token(text: Option<&str>) -> bool {
    let low = text.unwrap_or("").trim().to_lowercase();
    if low.is_empty() { return true; }
    if fullmatch(&NON_WORD_RE, &low) { return true; }
    if SIZE_TOKEN_RE.is_match(&low).unwrap_or(false) { return true; }
    if RANGE_ANY_RE.is_match(&low).unwrap_or(false) { return true; }
    for word in TECH_WORDS {
        if word.is_ascii() && word.len() <= 3 {
            // 短词独立成词：Python 用 (?<![a-z0-9])word(?![a-z0-9])
            if has_word(&low, word) { return true; }
        } else if low.contains(&word.to_lowercase()) {
            return true;
        }
    }
    false
}

fn has_word(s: &str, word: &str) -> bool {
    let w = word.to_lowercase();
    let mut start = 0;
    while let Some(pos) = s[start..].find(&w) {
        let i = start + pos;
        let before = s[..i].chars().next_back();
        let after = s[i + w.len()..].chars().next();
        let ok_before = before.map(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit())).unwrap_or(true);
        let ok_after = after.map(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit())).unwrap_or(true);
        if ok_before && ok_after { return true; }
        start = i + 1;
    }
    false
}

pub fn strip_release_noise(text: Option<&str>) -> String {
    let mut s = nfkc(text.unwrap_or(""));
    s = WWW_RE.replace_all(&s, " ").to_string();
    s = DECIMAL_DOT_RE.replace_all(&s, "\u{1}").to_string();
    s = SEASON_MARK_RE.replace_all(&s, " ").to_string();
    s = YEAR_PAREN_RE.replace_all(&s, " ").to_string();
    s = YEAR_BARE_RE.replace_all(&s, " ").to_string();
    s = RANGE_RE.replace_all(&s, " ").to_string();
    s = NOISE_WORDS_RE.replace_all(&s, " ").to_string();
    s = PUNCT_RE.replace_all(&s, " ").to_string();
    s = s.replace('\u{1}', ".");
    WS_RE.replace_all(&s, " ").trim().to_string()
}

/// 返回 (归并键, 展示名)。
pub fn folder_label(folder: Option<&str>) -> (String, String) {
    let text = nfkc(folder.unwrap_or(""));
    // fancy-regex 无 split，用 find_iter 手动切分（等价 re.split）
    let mut segments: Vec<String> = Vec::new();
    let mut last = 0usize;
    for m in FOLDER_SPLIT_RE.find_iter(&text).filter_map(|m| m.ok()) {
        segments.push(text[last..m.start()].trim().to_string());
        last = m.end();
    }
    segments.push(text[last..].trim().to_string());
    for c in BRACKET_CAPTURE_RE.captures_iter(&text).filter_map(|c| c.ok()) {
        segments.push(c.get(1).unwrap().as_str().trim().to_string());
    }
    let mut kept: Vec<String> = Vec::new();
    for seg in segments {
        if seg.is_empty() || is_tech_token(Some(&seg)) { continue; }
        let mut seg = seg;
        if SITE_NOISE_RE.is_match(&seg).unwrap_or(false) {
            seg = SITE_NOISE_RE.replace_all(&seg, " ").to_string();
            seg = seg.trim().to_string();
            if seg.is_empty() { continue; }
        }
        let cleaned = strip_release_noise(Some(&seg));
        if norm_title(Some(&cleaned)).chars().count() < 2 { continue; }
        let has_cjk = CJK_RE.is_match(&cleaned).unwrap_or(false);
        let has_latin = LATIN3_RE.is_match(&cleaned).unwrap_or(false);
        if !has_cjk && !has_latin { continue; }
        kept.push(cleaned);
    }
    let cjk: Vec<String> = kept.iter().filter(|t| {
        CJK_RE.is_match(t).unwrap_or(false) && !CJK_NOISE_RE.is_match(t).unwrap_or(false)
    }).cloned().collect();
    let chosen = if !cjk.is_empty() {
        cjk
    } else {
        kept.iter().filter(|t| LATIN3_RE.is_match(t).unwrap_or(false)).cloned().collect()
    };
    let mut seen = std::collections::HashSet::new();
    let display: String = chosen.iter().filter(|t| seen.insert((*t).clone()))
        .cloned().collect::<Vec<_>>().join(" ");
    let display: String = display.trim().chars().take(60).collect();
    if norm_title(Some(&display)).chars().count() < 2 {
        return (String::new(), String::new());
    }
    (format!("folder::{}", norm_title(Some(&display))), display)
}

pub fn clean_cn_key(row: &Row) -> String {
    let title_cn = row.title_cn_str();
    let cn = title_cn.trim();
    if cn.is_empty() || cn.contains('[') || cn.contains(']') || cn.chars().count() > 40 {
        return String::new();
    }
    if EXT_RE.is_match(cn).unwrap_or(false) { return String::new(); }
    let key = norm_title(Some(cn));
    if key.is_empty() { String::new() } else { format!("cn::{}", key) }
}

pub fn season_of(row: &Row) -> Option<i64> {
    if let Some(v) = py_int_opt(&row.season_no) { return Some(v); }
    let filename = row.filename_str();
    let parsed = magic_core::parse_filename(&filename);
    if let Some(n) = parsed.season_no {
        return py_int(&n.to_string()); // 直接 return，即使 _int→None
    }
    let path = row.path_str();
    let parent = path_parts(Some(&path));
    for part in parent[..parent.len().saturating_sub(1)].iter().rev() {
        if let Some(v) = season_from_text(Some(part)) { return Some(v); }
    }
    None
}

pub fn episode_of(row: &Row) -> Option<i64> {
    if let Some(v) = py_int_opt(&row.episode_no) { return Some(v); }
    let filename = row.filename_str();
    let parsed = magic_core::parse_filename(&filename);
    if let Some(n) = parsed.episode_no {
        if let Some(v) = py_int(&n.to_string()) { return Some(v); }
    }
    if let Some(m) = EPISODE_BRACKET_RE.captures(&filename).ok().flatten() {
        return py_int(m.get(1).unwrap().as_str());
    }
    None
}

pub fn fullmatch(re: &Regex, s: &str) -> bool {
    match re.captures(s).ok().flatten() {
        Some(m) => m.get(0).unwrap().start() == 0 && m.get(0).unwrap().end() == s.len(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_release_group_noise_from_display_label() {
        assert_eq!(strip_release_noise(Some("April Snow DTS -CHD")), "April Snow");
        assert_eq!(
            strip_release_noise(Some("B级文件 HD1080P CHS BT世界网")),
            "B级文件"
        );
        // 技术词独立成 token 时也要能判掉，避免短词误伤正文。
        assert!(is_tech_token(Some("CHS")));
        assert!(is_tech_token(Some("HD1080P")));
        assert!(!is_tech_token(Some("B级文件")));
    }
}
