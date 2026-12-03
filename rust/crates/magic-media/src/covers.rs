//! 封面纯逻辑：app/covers.py 的 norm_key / cover_key / season_key / cache_path /
//! manual_filename / cover_index / resolve_cover_many（精确部分）。
//! 文件 IO/网络/PIL 不在此 crate；这里只做键计算与索引解析，可离线对拍。

use fancy_regex::Regex;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::sync::LazyLock;

/// 标题归一化：去空白与标点后转小写。
/// 只去空格会让 `AURA Maryuuinkouga Saigo no Tatakai` 与登记的
/// `AURA ~Maryuuinkouga Saigo no Tatakai~` 匹配失败（封面明明存在却显示占位）。
pub fn norm_key(title: &str) -> String {
    let collapsed: String = title.chars().filter(|c| c.is_alphanumeric()).collect();
    collapsed.to_lowercase()
}

static EP_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\s*\[\s*\d{1,3}\s*\]|\s*第\s*\d{1,3}\s*[集话話]|\s*EP?\s*\d{1,3}|\s*[-_]?\s*(?<!\d)\d{1,3})\s*$",
    ).expect("EP_SUFFIX_RE")
});

static SEASON_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:[\s·・\-_:：]*第\s*([一二三四五六七八九十两\d]{1,3})\s*[季期]",
        r"|[\s·・\-_:：]*[Ss](?:eason)?\s*0?(\d{1,2})",
        r"|[\s·・\-_:：]*(\d{1,2})\s*(?:st|nd|rd|th)\s*[Ss]eason)\s*$",
    )).expect("SEASON_TAIL_RE")
});

static STRIP_SEASON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*(第[一二三四五六七八九十\d]{1,3}\s*[季期]|[Ss]\d{1,2})\s*$").expect("STRIP_SEASON_RE")
});

fn cn_digit(c: char) -> i64 {
    match c {
        '一' => 1, '二' => 2, '两' => 2, '三' => 3, '四' => 4,
        '五' => 5, '六' => 6, '七' => 7, '八' => 8, '九' => 9,
        _ => 0,
    }
}

/// 「二」「十二」「20」→ 数字；认不出 0。
pub fn cn_number(text: &str) -> i64 {
    let s = text.trim();
    if s.is_empty() { return 0; }
    if s.chars().all(|c| c.is_ascii_digit()) {
        return s.parse::<i64>().unwrap_or(0);
    }
    if s == "十" { return 10; }
    if let Some(pos) = s.find('十') {
        let head = &s[..pos];
        let tail = &s[pos + '十'.len_utf8()..];
        let tens = if head.is_empty() { 1 } else {
            let mut v = 0;
            for c in head.chars() { v += cn_digit(c); }
            if v == 0 { 1 } else { v }
        };
        let ones: i64 = tail.chars().map(cn_digit).sum();
        return tens * 10 + ones;
    }
    let mut v = 0;
    for c in s.chars() { v += cn_digit(c); }
    v
}

fn strip_season(title: &str) -> String {
    STRIP_SEASON_RE.replace(title, "").trim().to_string()
}

fn strip_ep_suffix(text: &str) -> String {
    EP_SUFFIX_RE.replace(text, "")
        .trim_matches(|c| matches!(c, ' ' | '-' | '_' | '·' | ':' | '：'))
        .to_string()
}

/// cover_key：去季标记 + 循环剥集号，作为搜索词。
pub fn cover_key(title: &str) -> String {
    let original = title.trim();
    let mut text = strip_season(original);
    let mut prev = String::new();
    while !text.is_empty() && prev != text {
        prev = text.clone();
        text = strip_ep_suffix(&text);
    }
    if text.is_empty() { original.to_string() } else { text }
}

/// season_key：保留季、去集号，季归一成 `#s{季号}`；无季时等于 cover_key。
pub fn season_key(title: &str) -> String {
    let original = title.trim();
    let mut text = original.to_string();
    let mut season = 0i64;
    loop {
        if text.is_empty() { break; }
        let mut matched = false;
        if let Ok(Some(caps)) = SEASON_TAIL_RE.captures(&text) {
            let num = cn_number(
                caps.get(1).or_else(|| caps.get(2)).or_else(|| caps.get(3))
                    .map(|m| m.as_str()).unwrap_or(""),
            );
            if num > 0 {
                if season == 0 { season = num; }
                text = text[..caps.get(0).unwrap().start()]
                    .trim_matches(|c| matches!(c, ' ' | '·' | '・' | '-' | '_' | ':' | '：'))
                    .to_string();
                matched = true;
            }
        }
        if matched { continue; }
        let trimmed = strip_ep_suffix(&text);
        if !trimmed.is_empty() && trimmed != text {
            text = trimmed;
            continue;
        }
        break;
    }
    let key = if text.is_empty() { cover_key(original) } else { cover_key(&text) };
    if key.is_empty() { return cover_key(original); }
    if season != 0 { format!("{key}#s{season}") } else { key }
}

/// cache_path 的文件名：sha1(norm_key)[:20].jpg。
pub fn cache_filename(title: &str) -> String {
    let digest = Sha1::digest(norm_key(title).as_bytes());
    let hex: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    format!("{hex}.jpg")
}

pub fn manual_filename(title: &str) -> String { cache_filename(&season_key(title)) }
pub fn manual_marker(title: &str) -> String { norm_key(&season_key(title)) }

/// 编译两张查找表：exact（原键+带季键）、base（去季键）。
pub fn cover_index(entries: &[(String, String)]) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut exact = HashMap::new();
    let mut base = HashMap::new();
    for (rec_title, filename) in entries {
        if filename.is_empty() { continue; }
        let key = norm_key(rec_title);
        if !key.is_empty() { exact.entry(key.clone()).or_insert_with(|| filename.clone()); }
        let season_norm = norm_key(&season_key(rec_title));
        if !season_norm.is_empty() && season_norm != key {
            exact.entry(season_norm).or_insert_with(|| filename.clone());
        }
        let base_key = norm_key(&strip_season(rec_title));
        if !base_key.is_empty() { base.entry(base_key).or_insert_with(|| filename.clone()); }
    }
    (exact, base)
}

/// 精确解析：给一组候选标题，返回 (结果键 → 文件名)。
/// `file_ok` 回调检查本地文件是否可用（调用方注入，避免本 crate 碰文件 IO）。
/// fuzzy 兜底由调用方用 magic_text::match_score 自行处理；这里只做哈希/索引精确命中。
pub fn resolve_cover_exact<F>(
    pairs: &[(String, Vec<String>)],
    entries: &[(String, String)],
    index: Option<&(HashMap<String, String>, HashMap<String, String>)>,
    file_ok: F,
) -> HashMap<String, String>
where
    F: Fn(&str) -> bool,
{
    let owned;
    let (exact, base) = match index {
        Some(i) => i,
        None => { owned = cover_index(entries); &owned }
    };
    let mut exists: HashMap<String, bool> = HashMap::new();
    let mut ok = |name: &str| -> bool {
        if name.is_empty() { return false; }
        *exists.entry(name.to_string()).or_insert_with(|| file_ok(name))
    };
    let mut out = HashMap::new();
    for (key, candidates) in pairs {
        let texts: Vec<&str> = candidates.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
        let mut hit = String::new();
        for text in &texts {
            let name = cache_filename(text);
            if name != "da39a3ee5e6b4b0d3255bf.jpg" && ok(&name) { hit = name; break; }
            let base_text = strip_season(text);
            if base_text != *text {
                let name = cache_filename(&base_text);
                if ok(&name) { hit = name; break; }
            }
            let norm = norm_key(text);
            if let Some(n) = exact.get(&norm) { if ok(n) { hit = n.clone(); break; } }
            let season_norm = norm_key(&season_key(text));
            if let Some(n) = exact.get(&season_norm) { if ok(n) { hit = n.clone(); break; } }
            let norm_base = norm_key(&base_text);
            if let Some(n) = base.get(&norm_base) { if ok(n) { hit = n.clone(); break; } }
        }
        if !hit.is_empty() { out.insert(key.clone(), hit); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cn_numbers() {
        assert_eq!(cn_number("一"), 1);
        assert_eq!(cn_number("十二"), 12);
        assert_eq!(cn_number("二十"), 20);
        assert_eq!(cn_number("25"), 25);
        assert_eq!(cn_number("十"), 10);
    }

    #[test]
    fn keys() {
        assert_eq!(norm_key(" A  B\tC "), "abc");
        // cover_key 只剥集号，不剥结尾季标记（季由 season_key 处理）
        assert_eq!(cover_key("葬送的芙莉莲 第2季 01"), "葬送的芙莉莲 第2季");
        assert_eq!(cover_key("葬送的芙莉莲 01"), "葬送的芙莉莲");
        assert_eq!(season_key("哥布林杀手 S2"), "哥布林杀手#s2");
        assert_eq!(season_key("哥布林杀手 第二季"), "哥布林杀手#s2");
        assert_eq!(season_key("哥布林杀手 · 第 2 季 - 03"), "哥布林杀手#s2");
        assert_eq!(season_key("无季 01"), cover_key("无季 01"));
        assert_eq!(cache_filename("test").len(), 24); // 20hex + .jpg
    }

    #[test]
    fn index_and_resolve() {
        let entries = vec![
            ("葬送的芙莉莲".to_string(), "aaa.jpg".to_string()),
            ("哥布林杀手 S2".to_string(), "bbb.jpg".to_string()),
        ];
        let (exact, base) = cover_index(&entries);
        // 两种季写法归一到同一 #s2 键
        assert_eq!(exact.get(&norm_key(&season_key("哥布林杀手 第二季"))), Some(&"bbb.jpg".to_string()));
        assert_eq!(norm_key(&season_key("哥布林杀手 S2")), norm_key(&season_key("哥布林杀手 第二季")));
        assert_eq!(base.get(&norm_key("葬送的芙莉莲")), Some(&"aaa.jpg".to_string()));
        let pairs = vec![
            ("k".to_string(), vec!["葬送的芙莉莲 01".to_string()]),
            ("s2".to_string(), vec!["哥布林杀手 第二季".to_string()]),
        ];
        let out = resolve_cover_exact(&pairs, &entries, None, |name| name == "aaa.jpg" || name == "bbb.jpg");
        assert_eq!(out.get("k"), Some(&"aaa.jpg".to_string()));
        assert_eq!(out.get("s2"), Some(&"bbb.jpg".to_string()));
    }

    #[test]
    fn norm_key_ignores_punctuation() {
        assert_eq!(
            norm_key("AURA Maryuuinkouga Saigo no Tatakai"),
            norm_key("AURA ~Maryuuinkouga Saigo no Tatakai~")
        );
        let entries = vec![(
            "AURA ~Maryuuinkouga Saigo no Tatakai~".to_string(),
            "aura.jpg".to_string(),
        )];
        let pairs = vec![(
            "card".to_string(),
            vec!["AURA Maryuuinkouga Saigo no Tatakai".to_string()],
        )];
        let out = resolve_cover_exact(&pairs, &entries, None, |name| name == "aura.jpg");
        assert_eq!(out.get("card"), Some(&"aura.jpg".to_string()));
    }
}
