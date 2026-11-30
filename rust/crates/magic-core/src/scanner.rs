//! 逐条复刻 app/scanner.py 的纯函数：parse_filename / should_ignore / _under_prefix。
//! 正则原文与 Python 保持一致；用 fancy-regex 支持 lookaround。
use fancy_regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

use crate::util::{collapse_ws, path_stem, py_int, strip_chars};

static BRACKET_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]").unwrap());
static PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").unwrap());
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\b(?:1080p|720p|2160p|4K|HEVC|x264|x265|H\.?264|H\.?265|AAC|FLAC|10bit|8bit|WEB-?Rip|WEB-?DL|BDRip|BluRay|ASSx?\d?|GB|Big5|简|繁|内嵌|外挂)\b").unwrap());
static SXXEYY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\bS(\d{1,2})E(\d{1,3})(?:-E?(\d{1,3}))?\b").unwrap());
static SEASON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?:Season|S)\s*(\d{1,2})(?!\d)|第\s*(\d{1,2})\s*(?:季|期)").unwrap());
static SEASON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\b(?:Season|S)\s*\d{1,2}\b|第\s*\d{1,2}\s*(?:季|期)|\b(?:2nd|3rd|1st)\s+Season\b").unwrap());
static EPISODE_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?:EP|Episode|第)\s*\d{1,3}\s*(?:话|集|話)?|(?<![A-Za-z0-9])E\d{1,3}(?![A-Za-z0-9])").unwrap());
static TRAILING_EP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)[-–—_.\s]\s*(\d{1,3})\s*(?:v\d)?\s*$").unwrap());
static XFORMAT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?<![\dA-Za-z])(\d{1,2})x(\d{1,3})(?!\d)").unwrap());
static EP_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| vec![
    Regex::new(r"(?:EP|Episode)\s*(\d{1,3})|第\s*(\d{1,3})\s*(?:话|集|話)").unwrap(),
    Regex::new(r"^\s*[-_]?\s*(\d{1,3})\s*(?:v\d)?\s*$").unwrap(),
    Regex::new(r"(?i)(?<![A-Za-z0-9])E(\d{1,3})(?![A-Za-z0-9])").unwrap(),
    Regex::new(r"[-_\s]\s*(\d{2,3})\s*(?:v\d)?\s*(?:[-_](?![A-Za-z])|[\s\[])").unwrap(),
]);
static BRACKET_EP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\s*(\d{1,3})\s*\]").unwrap());
static RANGE_EP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?<!\d)(\d{1,3})[-~–—](\d{1,3})(?!\d)(?!\s*[pPiI])").unwrap());
static YEAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(19\d{2}|20\d{2})\b").unwrap());
static ID_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)[\[{(]\s*(tmdb|tvdb)(?:id)?\s*[-_:= ]?\s*(\d{0,9})\s*[\]})]").unwrap());
static SPECIAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?<![A-Za-z])sp(?=\d|[^A-Za-z]|$)").unwrap());
static UNDERSCORE_DOT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[_\.]+").unwrap());
static DASH_EP_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-–—]\s*\d{1,3}\b.*$").unwrap());

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParsedFilename {
    pub title_guess: String,
    pub season_no: Option<i64>,
    pub episode_no: Option<i64>,
    pub year: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub episode_source: String,
    pub episode_confidence: String,
}

fn caps2(re: &Regex, s: &str) -> Option<(String, String, String)> {
    match re.captures(s).ok().flatten() {
        Some(c) => Some((
            c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default(),
            c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default(),
            c.get(3).map(|m| m.as_str().to_string()).unwrap_or_default(),
        )),
        None => None,
    }
}

fn group0(re: &Regex, s: &str) -> Option<String> {
    re.captures(s).ok().flatten().map(|c| c.get(0).unwrap().as_str().to_string())
}

/// 复刻 scanner.parse_filename。
pub fn parse_filename(filename: &str) -> ParsedFilename {
    let stem = path_stem(filename);
    let mut season: Option<i64> = None;
    let mut episode: Option<i64> = None;
    let mut ep_source = String::new();
    let mut ep_conf = String::new();

    // ① 作品 ID：ID_TAG_RE.findall → (kind, number)，空数字跳过但标签仍剥离
    let mut tmdb_id: Option<i64> = None;
    let mut tvdb_id: Option<i64> = None;
    for c in ID_TAG_RE.captures_iter(&stem).flatten() {
        let kind = c.get(1).map(|m| m.as_str()).unwrap_or("");
        let number = c.get(2).map(|m| m.as_str()).unwrap_or("");
        if number.is_empty() {
            continue;
        }
        let n = py_int(number).unwrap_or(0);
        if n == 0 {
            continue;
        }
        if kind.to_lowercase() == "tmdb" {
            if tmdb_id.is_none() { tmdb_id = Some(n); }
        } else if tvdb_id.is_none() {
            tvdb_id = Some(n);
        }
    }
    let id_clean = ID_TAG_RE.replace_all(&stem, " ").to_string();

    // ② 季集优先级：SxxEyy > xformat > 分支
    let s_ep = caps2(&SXXEYY_RE, &id_clean);
    let x_fmt = if s_ep.is_some() { None } else { caps2(&XFORMAT_RE, &id_clean) };
    if let Some((s, e, _)) = s_ep {
        season = py_int(&s);
        episode = py_int(&e);
        ep_source = "sxxeyy".into();
        ep_conf = "high".into();
    } else if let Some((s, e, _)) = x_fmt {
        season = py_int(&s);
        episode = py_int(&e);
        ep_source = "xformat".into();
        ep_conf = "medium".into();
    } else {
        if let Some((g1, g2, _)) = caps2(&SEASON_RE, &id_clean) {
            // Python: s.group(1) or s.group(2) —— 空串为假
            let token = if !g1.is_empty() { g1 } else { g2 };
            season = py_int(&token);
        }
        for (idx, pattern) in EP_PATTERNS.iter().enumerate() {
            let (g1, g2, _) = match caps2(pattern, &id_clean) {
                Some(v) => v,
                None => continue,
            };
            let number = if !g1.is_empty() { g1 } else { g2 };
            if number.is_empty() {
                continue;
            }
            episode = py_int(&number);
            match idx {
                0 => {
                    let g0 = group0(pattern, &id_clean).unwrap_or_default();
                    if g0.contains('第') {
                        ep_source = "chinese".into();
                    } else {
                        ep_source = "ep".into();
                    }
                    ep_conf = "high".into();
                }
                2 => { ep_source = "ep".into(); ep_conf = "high".into(); }
                1 => { ep_source = "bare".into(); ep_conf = "medium".into(); }
                _ => { ep_source = "numbered".into(); ep_conf = "medium".into(); }
            }
            break;
        }
        if episode.is_none() {
            if let Some((g1, _, _)) = caps2(&TRAILING_EP_RE, &id_clean) {
                episode = py_int(&g1);
                ep_source = "trailing".into();
                ep_conf = "medium".into();
            }
        }
        if episode.is_none() {
            if let Some((g1, _, _)) = caps2(&BRACKET_EP_RE, &id_clean) {
                episode = py_int(&g1);
                ep_source = "bracket".into();
                ep_conf = "low".into();
            }
        }
    }

    // ⑤ 区间降级：只降 medium/"" → low，source 保留原值
    if (ep_conf == "medium" || ep_conf.is_empty()) && RANGE_EP_RE.is_match(&id_clean).unwrap_or(false) {
        if ep_source.is_empty() { ep_source = "range".into(); }
        ep_conf = "low".into();
    }

    // ⑥ 年份（清洗前取）
    let year = caps2(&YEAR_RE, &id_clean).and_then(|(g, _, _)| py_int(&g));

    // ⑦ 标题清洗：顺序严格固定
    let mut cleaned = BRACKET_RE.replace_all(&id_clean, " ").to_string();
    cleaned = PAREN_RE.replace_all(&cleaned, " ").to_string();
    cleaned = TAG_RE.replace_all(&cleaned, " ").to_string();
    cleaned = SXXEYY_RE.replace_all(&cleaned, " ").to_string();
    cleaned = SEASON_WORD_RE.replace_all(&cleaned, " ").to_string();
    cleaned = EPISODE_WORD_RE.replace_all(&cleaned, " ").to_string();
    cleaned = YEAR_RE.replace_all(&cleaned, " ").to_string();
    cleaned = UNDERSCORE_DOT_RE.replace_all(&cleaned, " ").to_string();
    cleaned = DASH_EP_TAIL_RE.replace_all(&cleaned, " ").to_string();
    cleaned = strip_chars(&collapse_ws(&cleaned), " -_[]()").to_string();

    ParsedFilename {
        title_guess: if cleaned.is_empty() { stem } else { cleaned },
        season_no: season,
        episode_no: episode,
        year,
        tmdb_id,
        tvdb_id,
        episode_source: ep_source,
        episode_confidence: ep_conf,
    }
}

/// 复刻 scanner.should_ignore（config 常量由调用方注入）。
pub fn should_ignore(
    path: &str,
    ignore_dirs: &[String],
    video_exts: &[String],
    ignore_patterns: &[String],
) -> bool {
    let normalized = path.replace('/', "\\");
    let parts: Vec<&str> = normalized.split('\\').collect();
    if parts.iter().any(|p| ignore_dirs.iter().any(|d| d == p)) {
        return true;
    }
    let suffix = std::path::Path::new(path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()).to_lowercase())
        .unwrap_or_default();
    if !video_exts.iter().any(|e| e.to_lowercase() == suffix) {
        return true;
    }
    let stem = path_stem(path).to_lowercase();
    for tag in ignore_patterns {
        let token = tag.to_lowercase();
        if token == "sp" {
            if SPECIAL_RE.is_match(&stem).unwrap_or(false) {
                return true;
            }
        } else if stem.contains(&token) {
            return true;
        }
    }
    false
}

/// 复刻 scanner._under_prefix。
pub fn under_prefix(path: &str, prefix: &str) -> bool {
    let p = path.replace('/', "\\").to_lowercase();
    let pre = prefix.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    if pre.is_empty() {
        return false;
    }
    p == pre || p.starts_with(&(pre + "\\"))
}
