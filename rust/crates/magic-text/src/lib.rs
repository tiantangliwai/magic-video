//! Magic Video 字符串处理逻辑的 Rust 实现。
//!
//! 逐条复刻 `app/textmatch.py`（v0.1.9），通过 parity 测试验证行为一致。
//! 本 crate 为纯逻辑：不联网、不查库、不写文件。
//!
//! 关键 parity 约束：
//! - `normalize` 必须先小写再过滤，否则大写英文被整段抹掉。
//! - 长度与切片一律按 Unicode 码点，不是字节。
//! - `max(runs, key=len)` 并列时 Python 取**首个**，需手写。
//! - `sorted` 是稳定排序，用 `sort_by_key` 而非 `sort_unstable_by_key`。

#[cfg(feature = "python")]
mod python;

use fancy_regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

// ---------------------------------------------------------------------------
// 正则常量（逐条对应 app/textmatch.py L16-L41, L64-L72）
// fancy-regex 支持 lookbehind，标准 regex crate 不支持（_EP_TAIL_RE 用了 (?<!\d)）
// ---------------------------------------------------------------------------

static ZW_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\u{200b}-\u{200f}\u{feff}\u{a0}]").unwrap());
static LEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:\d+\s*[\.、)]\s+|[-–—•·*]+\s+|(?:番名|电影名|漫名|片名|剧名|作品名)\s*[:：]\s*)",
    )
    .unwrap()
});
static BOOK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[《<]([^》>]{2,40})[》>]").unwrap());
static PAREN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[（(\[【][^）)\]】]*[）)\]】]").unwrap());
static SEASON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\s*(?:第[一二三四五六七八九十\d]{1,3}\s*[季期]|[Ss]\s*\d{1,2}(?:\s*[-~～至]\s*\d{1,2}|\s*[Pp]art\s*\d{1,2})?|[Ss]eason\s*\d{1,2}|[Pp]art\s*\d{1,2}|\d{1,2}(?:st|nd|rd|th)\s+[Ss]eason|第\s*\d{1,3}\s*[集话話]))\s*$",
    )
    .unwrap()
});
static EP_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\s*\[\s*\d{1,3}\s*\]|\s*第\s*\d{1,3}\s*[集话話]|\s*EP?\s*\d{1,3}|\s*[-_]?\s*(?<!\d)\d{1,3})\s*$",
    )
    .unwrap()
});
static CJK_RUN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\u{4e00}-\u{9fff}]{2,}").unwrap());
static LATIN_RUN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z][A-Za-z0-9]{3,}").unwrap());
static NOISE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^0-9a-z\u{4e00}-\u{9fff}]+").unwrap());
static LATIN_DIGIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z0-9]").unwrap());
static TRAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s\-_·:：,，.。!！?？、~～#]+$").unwrap());
static LEAD_PUNCT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s\-_·:：,，.。!！?？、~～#]+").unwrap());
static RELEASE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\b(?:2160p|1080p|720p|480p|360p)\b|\b(?:WEB[-\s.]?(?:DL|Rip)|Blu[-\s.]?Ray|BDRip|HDRip|DVDRip|HDTV)\b|\b(?:HEVC|AVC|x26[45]|H\.?26[45]|10bit|8bit|Hi10P)\b|\b(?:AAC|FLAC|AC3|EAC3|DTS|OPUS|MP3)\d?(?:[.\s]?\d)?\b|\b(?:Ma10p|Chs|Cht|Jpn|Eng)\b|\[[^\[\]]{2,40}\]|\b[A-Z][A-Za-z0-9]*TV\b|\bKKTV\b|\bCR-WebRip\b)",
    )
    .unwrap()
});
static HASH_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[#｜|]+|\.\.\.").unwrap());
static COLON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[：:]").unwrap());
static COLON_DOT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[：:·・]+").unwrap());
static COMMA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[，,]").unwrap());
static WORD_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s._-]+").unwrap());

/// 阈值常量（对应 textmatch.py L183-184）
pub const LOOSE_MIN_CJK: usize = 4;
pub const LOOSE_BIGRAM_COVER: f64 = 0.6;

// ---------------------------------------------------------------------------
// 小辅助：fancy-regex 与 Python re 的 API 差异适配
// ---------------------------------------------------------------------------

fn is_cjk(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}

fn py_strip(s: &str) -> &str {
    s.trim()
}

fn py_strip_chars(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '-' | '_' | '·' | ':' | '：'))
}

/// 只替换第一处（对应 `re.sub(..., count=1)`）
fn replacen_once(re: &Regex, text: &str, rep: &str) -> String {
    match re.find(text) {
        Ok(Some(m)) => {
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..m.start()]);
            out.push_str(rep);
            out.push_str(&text[m.end()..]);
            out
        }
        _ => text.to_string(),
    }
}

/// 按正则切分，返回切片（对应 `re.split`）
fn split_re<'a>(re: &Regex, text: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut last = 0usize;
    for m in re.find_iter(text).flatten() {
        out.push(&text[last..m.start()]);
        last = m.end();
    }
    out.push(&text[last..]);
    out
}

/// 取 chars 数最长者，并列返回**首个**（Python max 的语义）
fn longest_by_chars<'a>(items: &[&'a str]) -> Option<&'a str> {
    let mut best: Option<&str> = None;
    let mut best_len = 0usize;
    for &item in items {
        let n = item.chars().count();
        if n > best_len {
            best_len = n;
            best = Some(item);
        }
    }
    best
}

// ---------------------------------------------------------------------------
// 公开函数（逐条对应 textmatch.py）
// ---------------------------------------------------------------------------

/// `normalize`：去零宽 → 小写 → 只保留 [0-9a-z\u4e00-\u9fff]。
pub fn normalize(text: &str) -> String {
    let no_zw = ZW_RE.replace_all(text, "");
    let lower = no_zw.to_lowercase();
    NOISE_RE.replace_all(&lower, "").into_owned()
}

/// `clean_title`：清成可展示标题，不改动文字主体。
pub fn clean_title(text: &str) -> String {
    let no_zw = ZW_RE.replace_all(text, "");
    let fullwidth_space = no_zw.replace('\u{3000}', " ");
    let stripped = py_strip(&fullwidth_space);
    let after_lead = replacen_once(&LEAD_RE, stripped, "");
    let after_lead_punct = LEAD_PUNCT_RE.replace_all(&after_lead, "");
    let after_trail = TRAIL_RE.replace_all(&after_lead_punct, "");
    py_strip(&after_trail).to_string()
}

/// `looks_like_release`：是不是发布组/压制参数串，而非作品名。
pub fn looks_like_release(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if RELEASE_RE.is_match(text).unwrap_or(false) {
        return true;
    }
    let words: Vec<&str> = split_re(&WORD_SPLIT_RE, text)
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect();
    let digits = words
        .iter()
        .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_numeric()))
        .count();
    words.len() >= 5 && digits >= 1 && !text.chars().any(is_cjk)
}

/// 反复剥季标记（对应 `_strip_tail` 第一轮）
fn strip_season_loop(mut text: String) -> String {
    loop {
        let next = py_strip(&SEASON_RE.replace_all(&text, "")).to_string();
        if next == text {
            return text;
        }
        text = next;
    }
}

/// `_strip_tail`：先反复剥季/部标记，再反复剥尾部集号，顺序不可反。
fn strip_tail(text: &str) -> String {
    let mut text = strip_season_loop(text.to_string());
    loop {
        let replaced = EP_TAIL_RE.replace_all(&text, "");
        let next = py_strip_chars(&replaced).to_string();
        if next == text {
            break;
        }
        text = next;
    }
    py_strip(&text).to_string()
}

/// `_usable`：太短或全是噪音的词不能拿去搜。
fn usable(text: &str) -> bool {
    if text.is_empty() || text.chars().count() > 34 {
        return false;
    }
    if text.chars().filter(|c| is_cjk(*c)).count() >= 2 {
        return true;
    }
    LATIN_RUN_RE.is_match(text).unwrap_or(false)
}

/// `query_variants`：按「最可能是站点/文件名里出现的写法」顺序返回去重关键词。
pub fn query_variants(title: &str, limit: usize) -> Vec<String> {
    let base = clean_title(title);
    if base.is_empty() {
        return vec![];
    }
    let mut candidates: Vec<String> = Vec::new();

    // 1) 《…》里的片名优先级最高
    for caps in BOOK_RE.captures_iter(&base).flatten() {
        if let Some(book) = caps.get(1) {
            candidates.push(strip_tail(&clean_title(book.as_str())));
        }
    }

    // 2) 标签式混排：中文优先（稳定排序）
    if base.contains('#') || base.contains("...") || base.contains('｜') {
        let mut segs: Vec<String> = split_re(&HASH_SPLIT_RE, &base)
            .into_iter()
            .map(clean_title)
            .filter(|s| !s.is_empty() && s != &base)
            .collect();
        segs.sort_by_key(|s| if s.chars().any(is_cjk) { 0 } else { 1 });
        candidates.extend(segs);
    }

    // 3) 去掉括号说明、季/集标记后的主标题
    let paren_removed = PAREN_RE.replace_all(&base, "");
    let plain = strip_tail(py_strip_chars(&paren_removed));
    candidates.push(plain.clone());

    if plain.contains('：') || plain.contains(':') || plain.contains('·') {
        if let Ok(Some(m)) = COLON_RE.find(&plain) {
            let head = py_strip(&plain[..m.start()]);
            candidates.push(strip_tail(head));
        }
        let spaced_owned = COLON_DOT_RE.replace_all(&plain, " ");
        let spaced = py_strip(&spaced_owned);
        if !spaced.is_empty() && spaced != plain {
            candidates.push(spaced.to_string());
        }
    }

    // 逗号前的第一段
    if plain.contains('，') || plain.contains(',') {
        if let Ok(Some(m)) = COMMA_RE.find(&plain) {
            candidates.push(strip_tail(py_strip(&plain[..m.start()])));
        }
    }

    // 4) 最长中文片段（并列取首个）
    let runs: Vec<&str> = CJK_RUN_RE
        .find_iter(&plain)
        .flatten()
        .map(|m| m.as_str())
        .collect();
    if let Some(longest) = longest_by_chars(&runs) {
        candidates.push(longest.to_string());
        if longest.chars().count() >= 12 && plain.chars().count() > 16 {
            let prefix: String = longest.chars().take(8).collect();
            candidates.push(prefix);
        }
    }

    // 5) 英文关键词（排除通用词）
    for m in LATIN_RUN_RE.find_iter(&base).flatten() {
        let word = m.as_str();
        if !matches!(
            word.to_lowercase().as_str(),
            "season" | "part" | "episode" | "movie" | "anime"
        ) {
            candidates.push(word.to_string());
        }
    }

    // 6) 完整标题兜底
    candidates.push(base);

    // 统一过滤 + 去重（保序）
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let eff_limit = limit.max(1);
    for cand in candidates {
        let item = clean_title(&cand);
        let key = normalize(&item);
        if key.is_empty() || seen.contains(&key) || !usable(&item) {
            continue;
        }
        seen.insert(key);
        out.push(item);
        if out.len() >= eff_limit {
            break;
        }
    }
    out
}

/// `_bigrams`：按码点切二字组
fn bigrams(text: &str) -> HashSet<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = HashSet::new();
    for i in 0..chars.len().saturating_sub(1) {
        let mut s = String::with_capacity(4);
        s.push(chars[i]);
        s.push(chars[i + 1]);
        out.insert(s);
    }
    out
}

/// `loose_title_hit`：词序不同但用字相同的同一译名。四条必须同时成立。
/// `haystack` 约定为已 normalize 的字符串。
pub fn loose_title_hit(variant: &str, haystack: &str) -> bool {
    let key = normalize(variant);
    if haystack.is_empty() {
        return false;
    }
    if key.chars().filter(|c| is_cjk(*c)).count() < LOOSE_MIN_CJK {
        return false;
    }
    if LATIN_DIGIT_RE.is_match(&key).unwrap_or(false) {
        return false;
    }
    let key_chars: HashSet<char> = key.chars().collect();
    let hay_chars: HashSet<char> = haystack.chars().collect();
    if !key_chars.is_subset(&hay_chars) {
        return false;
    }
    let grams = bigrams(&key);
    if grams.is_empty() {
        return false;
    }
    let hit_set = bigrams(haystack);
    let hit: HashSet<String> = grams.intersection(&hit_set).cloned().collect();
    if (hit.len() as f64 / grams.len() as f64) < LOOSE_BIGRAM_COVER {
        return false;
    }
    let key_vec: Vec<char> = key.chars().collect();
    if key_vec.len() < 2 {
        return false;
    }
    let first: String = key_vec[..2].iter().collect();
    let last: String = key_vec[key_vec.len() - 2..].iter().collect();
    hit.contains(&first) && hit.contains(&last)
}

/// 复刻 `difflib.SequenceMatcher(None, a, b).ratio()`。
fn sequence_matcher_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    let matches = count_matches(&a, &b, 0, a.len(), 0, b.len());
    2.0 * matches as f64 / total as f64
}

fn count_matches(a: &[char], b: &[char], alo: usize, ahi: usize, blo: usize, bhi: usize) -> usize {
    let (i, j, k) = find_longest_match(a, b, alo, ahi, blo, bhi);
    if k == 0 {
        return 0;
    }
    count_matches(a, b, alo, i, blo, j)
        + k
        + count_matches(a, b, i + k, ahi, j + k, bhi)
}

/// 对应 SequenceMatcher.find_longest_match：返回 (i, j, size)
fn find_longest_match(
    a: &[char],
    b: &[char],
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (idx, &ch) in b.iter().enumerate() {
        b2j.entry(ch).or_default().push(idx);
    }
    // autojunk：len(b) >= 200 时，出现次数 > len(b)//100 + 1 的字符视为 popular
    let mut popular: HashSet<char> = HashSet::new();
    if b.len() >= 200 {
        let threshold = b.len() / 100 + 1;
        for (&ch, positions) in &b2j {
            if positions.len() > threshold {
                popular.insert(ch);
            }
        }
    }

    let mut best_i = alo;
    let mut best_j = blo;
    let mut best_size = 0usize;
    let mut j2len: HashMap<usize, usize> = HashMap::new();

    for i in alo..ahi {
        let mut new_j2len: HashMap<usize, usize> = HashMap::new();
        if let Some(positions) = b2j.get(&a[i]) {
            if !popular.contains(&a[i]) {
                for &j in positions {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = if j == 0 {
                        1
                    } else {
                        j2len.get(&(j - 1)).copied().unwrap_or(0) + 1
                    };
                    new_j2len.insert(j, k);
                    if k > best_size {
                        best_i = i + 1 - k;
                        best_j = j + 1 - k;
                        best_size = k;
                    }
                }
            }
        }
        j2len = new_j2len;
    }

    // 扩展公共前后缀（autojunk 排除 popular）
    while best_i > alo
        && best_j > blo
        && best_size > 0
        && a[best_i - 1] == b[best_j - 1]
        && !popular.contains(&a[best_i - 1])
    {
        best_i -= 1;
        best_j -= 1;
        best_size += 1;
    }
    while best_i + best_size < ahi
        && best_j + best_size < bhi
        && a[best_i + best_size] == b[best_j + best_size]
        && !popular.contains(&a[best_i + best_size])
    {
        best_size += 1;
    }

    (best_i, best_j, best_size)
}

/// `match_score`：0~1 的标题相似度。
pub fn match_score(candidate: &str, want: &str) -> f64 {
    let a = normalize(candidate);
    let b = normalize(want);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    if a.contains(&b) || b.contains(&a) {
        let m = a.chars().count().min(b.chars().count());
        let n = a.chars().count().max(b.chars().count());
        return 0.85 + 0.15 * (m as f64 / n as f64);
    }
    let sa: HashSet<char> = a.chars().collect();
    let sb: HashSet<char> = b.chars().collect();
    let dice = if !sa.is_empty() && !sb.is_empty() {
        2.0 * sa.intersection(&sb).count() as f64 / (sa.len() + sb.len()) as f64
    } else {
        0.0
    };
    (dice * 0.7).max(sequence_matcher_ratio(&a, &b) * 0.8)
}

/// `matches`：候选标题是否命中任意关键词
pub fn matches(candidate: &str, variants: &[String], threshold: f64) -> bool {
    variants.iter().any(|v| match_score(candidate, v) >= threshold)
}

/// `local_hit`：本地文件名匹配，只认关键词完整出现在归一化文本里。
pub fn local_hit(haystack: &str, variants: &[String]) -> bool {
    if haystack.is_empty() {
        return false;
    }
    for v in variants {
        let key = normalize(v);
        if key.chars().count() >= 3 && haystack.contains(&key) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skeleton_compiles() {
        assert_eq!(normalize("abc"), "abc");
    }
}
