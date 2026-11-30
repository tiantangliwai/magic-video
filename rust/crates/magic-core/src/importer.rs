//! 逐条复刻 app/importer.py 的纯函数：文本清洗、季集解析、发布组标题归并。
//! 不联网、不查库、不读文件。
use fancy_regex::Regex;
use std::sync::LazyLock;

use crate::util::{
    collapse_ws, dedup_ordered, max_by_len_first, nfkc, py_int, py_isdigit, py_len,
    strip_chars,
};

// ---------- 常量（正则原文与 Python 一致）----------
static SEASON_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| vec![
    Regex::new(r"(?i)第\s*(?:(\d{1,2})|([一二三四五六七八九十]))\s*(?:季|期)").unwrap(),
    Regex::new(r"(?i)[Ss](?:eason)?\s*(\d{1,2})\b").unwrap(),
    Regex::new(r"\b(\d{1,2})\s*(?:季|期)").unwrap(),
]);
static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(\d{1,3})\s*(?:[-~～—至]|到)\s*(\d{1,3})\s*(?:话|集|話)?").unwrap());
static EPISODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)第?\s*(\d{1,3})\s*(?:话|集|話|ep)\b").unwrap());
static YEAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"[（(]\s*(19\d{2}|20\d{2})\s*[)）]|\b(19\d{2}|20\d{2})\b").unwrap());

static ZERO_WIDTH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"[\u200b\u200c\u200d\u2060\ufeff]").unwrap());
static ASIDE_PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"\s*[（(][^）)]*(?:完|可选|集|话|話|年|稍弱|篇|全集|剧场版|完结)[^）)]*[)）]").unwrap());
static ANY_PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"\s*[（(][^）)]*[)）]").unwrap());
static COMPLETION_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?:\s*[-–—~～]+\s*|\s+|[（(]\s*)(?:完|已看完|看完了|完结)(?:\s*[)）])?\s*$").unwrap());
static BOOK_QUOTE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r#"[《》〈〉"“”]"#).unwrap());
static ASIDE_COLON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"[：:]\s*[^，。；、\n]*(?:[，。；、]|$)").unwrap());
static SEASON_ONLY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"^\s*(?:[Ss](?:eason)?\s*\d{1,3}|第[一二三四五六七八九十\d]{1,3}\s*(?:季|期))\s*$").unwrap());
static MOVIE_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)^\s*(?:剧场版|电影版|OVA|OAD|特别篇|After Story)\b").unwrap());
static NOISE_SENTENCE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?:拜托您|有哪些新作|能不能帮我|麻烦您|请继续|最后可以再|我导入的|如上所示)").unwrap());
static LEADING_SEASON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"^\s*(?:([Ss](?:eason)?\s*\d{1,2})|(第[一二三四五六七八九十\d]{1,3}\s*(?:季|期)))\s*[:：]?\s*").unwrap());
static CN_SEASON_CHAIN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"([一二三四五六七八九十]{2,3})季\s*$").unwrap());
static DIRTY_SHELL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"\s*[（(][\s,，、年集话話完结可选稍弱篇全集剧场版·]*[)）]").unwrap());
static LEADING_COLON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"^\s*[：:]\s*").unwrap());
static JUNK_TITLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"^[\s\-–—~～。·、,，]*完?[\s。·]*$").unwrap());
static BOOK_EXTRACT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"《([^》]+)》").unwrap());
static WAVE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<!\d)~(?!\d)").unwrap());
static YEAR_PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"[（(]\s*(19|20)\d{2}\s*[)）]").unwrap());
static EN_SEASON_STRIP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\b(?:2nd|3rd|1st|S\d{1,3})\b").unwrap());
static LEADING_S_STRIP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"^\s*[Ss](?:eason)?\s*\d{1,3}\b").unwrap());
static LEADING_S_MATCH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"^\s*[Ss](?:eason)?\s*\d{1,3}\b").unwrap());

// 发布组文件名
static RELEASE_BRACKET_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"[\[【]([^\[\]【】]{1,60})[\]】]").unwrap());
static RELEASE_BRACKET_CJK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"[\u4e00-\u9fff]{2,}").unwrap());
static RELEASE_EP_SEG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"\d{1,4}(?:v\d)?").unwrap());
static RELEASE_NOISE_SEG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?:1080p|720p|2160p|4k|10bit|8bit|hevc|x26[45]|h26[45]|bdrip|bluray|web-?rip|web-?dl|flac|aac|ac3|dts|raws?|chs|cht|jap|gb|big5|简|繁|内嵌|外挂|xksub|kktv|字幕组|压制|制作组|发布组|合集|完结|剧场版)").unwrap());
static STRIP_EP_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)[\s\-_\[（(]+(\d{1,4})\s*(?:END|Fin|完结)?[\s\]）)]*$").unwrap());

const CN_DIGITS: &[(&str, i64)] = &[
    ("一", 1), ("二", 2), ("三", 3), ("四", 4), ("五", 5),
    ("六", 6), ("七", 7), ("八", 8), ("九", 9), ("十", 10),
];
const MOVIE_WORDS: &[&str] = &[
    "剧场版", "电影版", "OVA", "OAD", "特别篇", "After Story", "序", "破", "Q", "终",
];

fn cn_digit(c: &str) -> Option<i64> {
    CN_DIGITS.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)
}

/// 复刻 importer.normalize_title。
pub fn normalize_title(text: Option<&str>) -> String {
    let mut title = strip_chars(text.unwrap_or("").trim(), " \t\r\n").to_string();
    title = YEAR_PAREN_RE.replace_all(&title, " ").to_string();
    title = collapse_ws(&title);
    title = strip_chars(&title, " ,，、\t-–—:：。·").to_string();
    title = WAVE_RE.replace_all(&title, "～").to_string();
    title = collapse_ws(&title);
    title.trim().to_string()
}

/// 复刻 importer.clean_line。
pub fn clean_line(raw: Option<&str>) -> String {
    let mut text = nfkc(raw.unwrap_or(""));
    text = ZERO_WIDTH_RE.replace_all(&text, "").replace('\u{3000}', " ");
    text = COMPLETION_RE.replace_all(&text, "").to_string();
    text = ASIDE_PAREN_RE.replace_all(&text, " ").to_string();
    text = ANY_PAREN_RE.replace_all(&text, " ").to_string();
    text = BOOK_QUOTE_RE.replace_all(&text, "").to_string();
    text = ASIDE_COLON_RE.replace_all(&text, " ").to_string();
    text = collapse_ws(&text);
    normalize_title(Some(&text))
}

/// 复刻 importer.clean_watched_title（冒号按书名号位置区分）。
pub fn clean_watched_title(title: Option<&str>) -> String {
    let mut text = nfkc(title.unwrap_or(""));
    text = ZERO_WIDTH_RE.replace_all(&text, "").replace('\u{3000}', " ");
    text = COMPLETION_RE.replace_all(&text, "").to_string();
    text = DIRTY_SHELL_RE.replace_all(&text, " ").to_string();
    if let Some(close) = text.find('》') {
        let head = text[..close + '》'.len_utf8()].to_string();
        let tail = text[close + '》'.len_utf8()..].to_string();
        text = format!("{}{}", head, ASIDE_COLON_RE.replace_all(&tail, " "));
    }
    text = BOOK_QUOTE_RE.replace_all(&text, "").to_string();
    text = LEADING_COLON_RE.replace_all(&text, "").to_string();
    text = text.replace(':', "：");
    text = WAVE_RE.replace_all(&text, "～").to_string();
    normalize_title(Some(&text))
}

/// 复刻 importer._season_tokens。
pub fn season_tokens(text: &str) -> (Vec<i64>, String) {
    let mut seasons: Vec<i64> = Vec::new();
    let mut work = text.to_string();

    if let Some(m) = CN_SEASON_CHAIN_RE.captures(&work).ok().flatten() {
        let g = m.get(1).unwrap().as_str();
        for c in g.chars() {
            if let Some(v) = cn_digit(&c.to_string()) { seasons.push(v); }
        }
        let start = m.get(0).unwrap().start();
        let end = m.get(0).unwrap().end();
        work = format!("{} {}", &work[..start], &work[end..]);
    }

    for pattern in SEASON_RES.iter() {
        loop {
            let m = match pattern.captures(&work).ok().flatten() {
                Some(m) => m,
                None => break,
            };
            let g1 = m.get(1).map(|x| x.as_str()).unwrap_or("");
            let g2 = m.get(2).map(|x| x.as_str()).unwrap_or("");
            let token = if !g1.is_empty() { g1 } else if !g2.is_empty() { g2 } else { "1" };
            let value = if py_isdigit(token) {
                py_int(token).unwrap_or(0)
            } else {
                cn_digit(token).unwrap_or(0)
            };
            if value != 0 { seasons.push(value); }
            let start = m.get(0).unwrap().start();
            let end = m.get(0).unwrap().end();
            work = format!("{} {}", &work[..start], &work[end..]);
        }
    }
    (dedup_ordered(seasons), work)
}

/// 复刻 importer._looks_like_season_only。
pub fn looks_like_season_only(text: &str) -> bool {
    if text.is_empty() { return true; }
    if SEASON_ONLY_RE.is_match(text).unwrap_or(false) { return true; }
    let stripped = EN_SEASON_STRIP_RE.replace_all(text, " ").to_string();
    let stripped = stripped.trim();
    if MOVIE_WORDS.contains(&stripped) { return true; }
    if MOVIE_PREFIX_RE.is_match(text).unwrap_or(false) && py_len(text) <= 40 { return true; }
    if LEADING_S_MATCH_RE.is_match(text).unwrap_or(false) && py_len(text) <= 40 { return true; }
    false
}

/// 复刻 importer._movie_note。
pub fn movie_note(text: &str) -> String {
    let cleaned = LEADING_S_STRIP_RE.replace_all(&clean_line(Some(text)), "").to_string();
    strip_chars(cleaned.trim(), " -–—:：。").to_string()
}

/// 复刻 importer._season_key：int(value or 0)，异常→0，再 `or 1`。
/// 接收字符串以覆盖 Python int() 的容错（None/""/"abc"→1，" 3 "→3）。
pub fn season_key(value: Option<&str>) -> i64 {
    let n = value.and_then(py_int).unwrap_or(0);
    if n == 0 { 1 } else { n }
}

/// 复刻 importer._sync_key。
pub fn sync_key(title: Option<&str>, season: Option<&str>) -> String {
    format!("{}|{}", title.unwrap_or("").trim().to_lowercase(), season_key(season))
}

/// 复刻 importer._strip_episode_suffix。
pub fn strip_episode_suffix(title: &str, episode_no: Option<i64>) -> String {
    let ep = match episode_no { Some(n) => n, None => return title.to_string() };
    if title.is_empty() { return title.to_string(); }
    let m = match STRIP_EP_SUFFIX_RE.captures(title).ok().flatten() {
        Some(m) => m,
        None => return title.to_string(),
    };
    let g = m.get(1).unwrap().as_str();
    if py_int(g) != Some(ep) { return title.to_string(); }
    let stripped = strip_chars(&title[..m.get(0).unwrap().start()], " -_[]()（）").to_string();
    if stripped.is_empty() { title.to_string() } else { stripped }
}

/// 复刻 importer.work_title_from_filename。
pub fn work_title_from_filename(title: Option<&str>, episode_no: Option<i64>) -> String {
    let text = title.unwrap_or("").trim();
    if text.is_empty() { return text.to_string(); }
    let segments: Vec<String> = RELEASE_BRACKET_RE.captures_iter(text)
        .filter_map(|c| c.ok())
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        .collect();
    if segments.len() >= 2 {
        let mut cjk_segments: Vec<String> = Vec::new();
        let mut has_marker = false;
        for seg in &segments {
            if seg.is_empty() { continue; }
            if is_fullmatch(&RELEASE_EP_SEG_RE, seg) { has_marker = true; continue; }
            if RELEASE_NOISE_SEG_RE.is_match(seg).unwrap_or(false)
                || !RELEASE_BRACKET_CJK_RE.is_match(seg).unwrap_or(false) {
                has_marker = true;
                continue;
            }
            cjk_segments.push(seg.clone());
        }
        if has_marker && cjk_segments.len() == 1 {
            return clean_watched_title(Some(&cjk_segments[0]));
        }
        if has_marker && cjk_segments.len() > 1 {
            if let Some(best) = max_by_len_first(cjk_segments) {
                return clean_watched_title(Some(&best));
            }
        }
    }
    clean_watched_title(Some(&strip_episode_suffix(text, episode_no)))
}

/// 复刻 importer.episode_from_filename。
pub fn episode_from_filename(title: Option<&str>, episode_no: Option<i64>) -> Option<i64> {
    if let Some(n) = episode_no {
        return Some(n); // PyO3 层已在 int 解析失败时传 None
    }
    let text = title.unwrap_or("").trim();
    let found: Vec<i64> = RELEASE_BRACKET_RE.captures_iter(text)
        .filter_map(|c| c.ok())
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        .filter(|seg| is_fullmatch(&RELEASE_EP_SEG_RE, seg))
        .filter_map(|seg| py_int(&seg))
        .collect();
    if found.len() == 1 { Some(found[0]) } else { None }
}

fn is_fullmatch(re: &Regex, s: &str) -> bool {
    match re.captures(s).ok().flatten() {
        Some(m) => m.get(0).unwrap().start() == 0 && m.get(0).unwrap().end() == s.len(),
        None => false,
    }
}

// 供 records.rs 使用
pub(crate) fn range_re() -> &'static Regex { &RANGE_RE }
pub(crate) fn episode_re() -> &'static Regex { &EPISODE_RE }
pub(crate) fn year_re() -> &'static Regex { &YEAR_RE }
pub(crate) fn leading_season_re() -> &'static Regex { &LEADING_SEASON_RE }
pub(crate) fn noise_sentence_re() -> &'static Regex { &NOISE_SENTENCE_RE }
pub(crate) fn book_extract_re() -> &'static Regex { &BOOK_EXTRACT_RE }
pub(crate) fn junk_title_re() -> &'static Regex { &JUNK_TITLE_RE }
