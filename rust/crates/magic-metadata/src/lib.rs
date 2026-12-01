//! 中文名匹配元数据纯逻辑（任务 56）：normalize / strip_season / season_hint /
//! 内存索引与 lookup_local。对齐 app/metadata.py，供 parity 对拍与 magic-app 调用。
//! 网络请求与缓存三态在 online 模块。

pub mod fetcher;
pub mod online;

use fancy_regex::Regex;
use magic_core::util::nfkc;
use serde_json::{Map, Value};
use std::collections::HashMap;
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

static_re!(BRACKET_RE, r"[\[\(（【][^\]\)）】]*[\]\)）】]");
static_re!(YEAR_RE, r"\b(?:19|20)\d{2}\b");
static_re!(NOISE_RE, r"(?i)\b(?:1080p|720p|2160p|4k|hevc|x264|x265|h264|h265|aac|flac|10bit|8bit|web-?rip|web-?dl|bdrip|bluray|ass|简|繁|内嵌|外挂|v\d)\b");
static_re!(UNDER_DOT_RE, r"[_\.]+");
static_re!(NON_ALNUM_RE, r"[^\w\u4e00-\u9fff\u3040-\u30ff\uac00-\ud7af]+");
static_re!(WS_RE, r"\s+");
static_re!(SEASON_RE, r"(?i)\bS(\d{1,2})\b|\bSeason\s*(\d{1,2})\b|第\s*(\d{1,2})\s*(?:季|期)|第\s*([一二三四五六七八九十])\s*(?:季|期)");
static_re!(ORDINAL_SEASON_RE, r"(?i)\b(?:2nd|3rd|1st)\s+season\b");
static_re!(CJK_RE, r"[\u4e00-\u9fff]");

/// Python `unicodedata.normalize("NFKC", s).lower().strip()` + 噪声清洗。
pub fn normalize(title: &str) -> String {
    if title.is_empty() {
        return String::new();
    }
    let folded = nfkc(title);
    let lower = folded.to_lowercase();
    let trimmed = lower.trim();
    let no_bracket = BRACKET_RE().replace_all(trimmed, " ");
    let no_year = YEAR_RE().replace_all(&no_bracket, " ");
    let no_noise = NOISE_RE().replace_all(&no_year, " ");
    let no_under = UNDER_DOT_RE().replace_all(&no_noise, " ");
    let no_punct = NON_ALNUM_RE().replace_all(&no_under, " ");
    WS_RE().replace_all(&no_punct, " ").trim().to_string()
}

/// 去季数后缀后 normalize（"Title S2" 与 "Title" 归一到同一部）。
pub fn strip_season(title: &str) -> String {
    if title.is_empty() {
        return String::new();
    }
    let folded = nfkc(title);
    let no_season = SEASON_RE().replace_all(&folded, " ");
    let no_ordinal = ORDINAL_SEASON_RE().replace_all(&no_season, " ");
    normalize(&no_ordinal)
}

/// 从标题里解析季号（S2/Season 2/第2季/第二季），无则 None。
pub fn season_hint(text: &str) -> Option<i64> {
    let folded = nfkc(text);
    let caps = SEASON_RE().captures(&folded).ok()??;
    for i in 1..=4 {
        if let Some(m) = caps.get(i) {
            let g = m.as_str();
            if g.is_empty() {
                continue;
            }
            if g.chars().all(|c| c.is_ascii_digit()) {
                return g.parse::<i64>().ok();
            }
            return cn_digit(g);
        }
    }
    None
}

fn cn_digit(s: &str) -> Option<i64> {
    let n = match s {
        "一" => 1, "二" => 2, "三" => 3, "四" => 4, "五" => 5,
        "六" => 6, "七" => 7, "八" => 8, "九" => 9, "十" => 10,
        _ => return None,
    };
    Some(n)
}

pub fn has_cjk(s: &str) -> bool {
    CJK_RE().is_match(s).unwrap_or(false)
}

/// 索引条目构造器（对齐 _entry）。
pub fn entry(cn: &str, orig: &str, aliases: &[String], bgm: Option<Value>, season: Option<i64>, source: &str) -> Value {
    let mut m = Map::new();
    m.insert("title_cn".into(), Value::String(cn.to_string()));
    m.insert("title_orig".into(), Value::String(orig.to_string()));
    m.insert("bgm_id".into(), bgm.unwrap_or(Value::Null));
    m.insert("season_no".into(), season.map(|n| json_num(n)).unwrap_or(Value::Null));
    m.insert("source".into(), Value::String(source.to_string()));
    m.insert("aliases".into(), Value::Array(aliases.iter().cloned().map(Value::String).collect()));
    Value::Object(m)
}

fn json_num(n: i64) -> Value {
    serde_json::from_str(&n.to_string()).unwrap_or(Value::Null)
}

fn season_no_of(e: &Value) -> Option<i64> {
    e.get("season_no").and_then(|v| v.as_i64())
}

/// 内存索引：保留 Python dict 的插入顺序（模糊匹配按此顺序取第一个）。
pub struct Index {
    exact: HashMap<String, Value>,
    order: Vec<(String, Value)>,
}

impl Index {
    pub fn new() -> Self {
        Self { exact: HashMap::new(), order: Vec::new() }
    }

    fn put(&mut self, key: String, value: Value, overwrite: bool) {
        if key.is_empty() { return; }
        if overwrite {
            if !self.exact.contains_key(&key) {
                self.order.push((key.clone(), value.clone()));
            }
            self.exact.insert(key, value);
        } else if !self.exact.contains_key(&key) {
            self.order.push((key.clone(), value.clone()));
            self.exact.insert(key, value);
        }
    }

    /// 对齐 _add_index：normalize(key) 长度 ≥3，strip_season(key) 长度 ≥4。
    pub fn add(&mut self, e: &Value, keys: &[String], overwrite: bool) {
        for key in keys {
            if key.is_empty() { continue; }
            let n = normalize(key);
            if n.chars().count() >= 3 {
                self.put(n, e.clone(), overwrite);
            }
            let base = strip_season(key);
            if base.chars().count() >= 4 {
                self.put(base, e.clone(), overwrite);
            }
        }
    }

    /// 对齐 lookup_local：精确 → 去季 → 谨慎包含（含季号冲突保护）。
    pub fn lookup(&self, title: &str, exact_only: bool) -> Option<Value> {
        if title.is_empty() { return None; }
        let query = normalize(title);
        if query.is_empty() { return None; }
        let wanted = season_hint(title);
        let mut hit = self.exact.get(&query).cloned();
        if hit.is_none() && !exact_only {
            let base = strip_season(title);
            if let Some(bh) = self.exact.get(&base) {
                let conflict = wanted.is_some()
                    && season_no_of(bh).is_some()
                    && season_no_of(bh) != wanted;
                if !conflict { hit = Some(bh.clone()); }
            }
        }
        if hit.is_none() && !exact_only && query.chars().count() >= 7 {
            for (key, e) in &self.order {
                let klen = key.chars().count();
                let qlen = query.chars().count();
                if klen >= 7 && (query.contains(key) || key.contains(&query)) && klen.abs_diff(qlen) <= 10 {
                    let conflict = wanted.is_some() && season_no_of(e).is_some() && season_no_of(e) != wanted;
                    if conflict { continue; }
                    hit = Some(e.clone());
                    break;
                }
            }
        }
        hit
    }
}

/// 对齐 lookup_season：base_title + 季后缀精确查，返回该季中文名。
pub fn lookup_season(index: &Index, base_title: &str, season: i64) -> Option<String> {
    if base_title.is_empty() || season <= 1 { return None; }
    for suffix in [
        format!(" S{}", season),
        format!(" Season {}", season),
        format!(" 第{}季", season),
        format!(" 第{}期", season),
    ] {
        let q = format!("{}{}", base_title, suffix);
        if let Some(hit) = index.lookup(&q, true) {
            if let Some(cn) = hit.get("title_cn").and_then(|v| v.as_str()) {
                if !cn.is_empty() && cn != base_title { return Some(cn.to_string()); }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_basics() {
        // 括号整段去掉（对齐 Python：normalize("【...】...") 为空）
        assert_eq!(normalize("【葬送的芙莉莲】1080p 2023"), "");
        assert_eq!(normalize("葬送的芙莉莲 1080p 2023"), "葬送的芙莉莲");
        assert_eq!(normalize("ＡＢＣ　def"), "abc def");
        assert_eq!(strip_season("哥布林杀手 S2"), "哥布林杀手");
        assert_eq!(strip_season("Overlord 第二季"), "overlord");
        assert_eq!(season_hint("哥布林杀手 S2"), Some(2));
        assert_eq!(season_hint("哥布林杀手 Season 3"), Some(3));
        assert_eq!(season_hint("哥布林杀手 第二季"), Some(2));
        assert_eq!(season_hint("无季 01"), None);
        assert!(has_cjk("葬送的芙莉莲"));
        assert!(!has_cjk("Frieren"));
    }

    #[test]
    fn index_lookup() {
        let mut idx = Index::new();
        let e = entry("哥布林杀手", "Goblin Slayer", &["哥布林杀手 S2".into()], None, Some(2), "builtin");
        idx.add(&e, &["Goblin Slayer".into(), "哥布林杀手".into(), "哥布林杀手 S2".into()], false);
        assert_eq!(idx.lookup("Goblin Slayer", true).unwrap()["title_cn"], "哥布林杀手");
        let s2 = idx.lookup("哥布林杀手 S2", false).unwrap();
        assert_eq!(s2["title_cn"], "哥布林杀手");
    }
}
