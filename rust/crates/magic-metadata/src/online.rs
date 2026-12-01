//! 在线刮削状态机（任务 56）：配置缓存 / 限速 / 退避 / scrape_cache 三态。
//! 对齐 app/metadata.py 的 _online_config / _throttle / _paused / _cache_lookup / _cache_put。
//! 网络发包在 fetcher 模块；这里只做可离线验证的纯逻辑与 DB 读写。

use magic_core::util::nfkc;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[allow(dead_code)]
pub const USER_AGENT: &str = "MagicVideo/0.1.9 (local personal tool)";

/// 在线配置（对齐 _online_config 的返回结构）。
#[derive(Debug, Clone, PartialEq)]
pub struct OnlineConfig {
    pub mode: String,
    pub base: String,
    pub proxy: String,
    pub rate_ms: i64,
}

impl OnlineConfig {
    /// 从 settings map 构造（Python int(float(x)) 容错）。
    pub fn from_settings(s: &HashMap<String, String>) -> Self {
        let get = |k: &str| -> String { s.get(k).cloned().unwrap_or_default() };
        let rate = parse_int_float(&get("bangumi_rate_ms"), 250).max(0);
        let mode = {
            let m = get("metadata_source");
            if m.is_empty() { "cache_first".to_string() } else { m }
        };
        let base = {
            let b = get("bangumi_base");
            if b.is_empty() { "https://api.bgm.tv".to_string() } else { b.trim_end_matches('/').to_string() }
        };
        Self { mode, base, proxy: get("http_proxy").trim().to_string(), rate_ms: rate }
    }

    pub fn is_local_only(&self) -> bool { self.mode == "local_only" }
}

/// Python `int(float(s))`，失败回退 default。
pub fn parse_int_float(s: &str, default: i64) -> i64 {
    if s.trim().is_empty() { return default; }
    match s.trim().parse::<f64>() {
        Ok(f) if f.is_finite() => f as i64,
        _ => default,
    }
}

/// 配置缓存（3 秒有效，对齐 _CFG_CACHE）。
pub struct CfgCache {
    inner: Mutex<CfgCacheInner>,
}
struct CfgCacheInner {
    cfg: Option<OnlineConfig>,
    at: Option<Instant>,
}
impl CfgCache {
    pub fn new() -> Self {
        Self { inner: Mutex::new(CfgCacheInner { cfg: None, at: None }) }
    }
    /// 命中 3 秒缓存则返回 None，否则返回需要重读的设置。
    pub fn needs_refresh(&self) -> bool {
        let g = self.inner.lock().unwrap();
        match (g.cfg.as_ref(), g.at) {
            (Some(_), Some(at)) => at.elapsed() >= Duration::from_secs(3),
            _ => true,
        }
    }
    pub fn get(&self) -> Option<OnlineConfig> {
        let g = self.inner.lock().unwrap();
        if g.at.map(|at| at.elapsed() < Duration::from_secs(3)).unwrap_or(false) {
            g.cfg.clone()
        } else { None }
    }
    pub fn set(&self, cfg: OnlineConfig) {
        let mut g = self.inner.lock().unwrap();
        g.cfg = Some(cfg);
        g.at = Some(Instant::now());
    }
    pub fn reset(&self) {
        let mut g = self.inner.lock().unwrap();
        g.cfg = None;
        g.at = None;
    }
}

/// 状态码：对齐 search_online 的返回语义。
#[derive(Debug, Clone, PartialEq)]
pub enum ScrapeState {
    /// 有未过期记录，缓存命中（可能成功也可能负缓存）
    Seen(Option<Value>),
    /// 没查过或过期，应联网
    Miss,
}

/// 解析 scrape_cache 行 → 三态。对齐 _cache_lookup（不含 hits 自增）。
pub fn classify_row(row: Option<&Map<String, Value>>, now: &str) -> ScrapeState {
    let r = match row { Some(r) => r, None => return ScrapeState::Miss };
    let expired = r.get("expires_at")
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty() && s <= now)
        .unwrap_or(false);
    if expired { return ScrapeState::Miss; }
    let status = r.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let cn = r.get("title_cn").and_then(|v| v.as_str()).unwrap_or("");
    if status != "hit" || cn.is_empty() {
        return ScrapeState::Seen(None); // 负缓存命中，不要再发包
    }
    let mut m = Map::new();
    m.insert("title_cn".into(), json!(cn));
    m.insert("title_orig".into(), json!(r.get("title_orig").and_then(|v| v.as_str()).unwrap_or("")));
    m.insert("bgm_id".into(), r.get("bgm_id").cloned().unwrap_or(Value::Null));
    m.insert("season_no".into(), r.get("season_no").cloned().unwrap_or(Value::Null));
    m.insert("source".into(), json!("online"));
    m.insert("aliases".into(), json!(Vec::<String>::new()));
    ScrapeState::Seen(Some(Value::Object(m)))
}

/// 计算缓存过期时间字符串。对齐 _cache_put 的 TTL 规则。
/// ttl_sec=0 表示长期有效（返回 None）。
pub fn expires_at(ttl_sec: i64, now_epoch: i64) -> Option<String> {
    if ttl_sec <= 0 { return None; }
    // Python 用 datetime.now()+timedelta 生成 "%Y-%m-%d %H:%M:%S"。
    // 这里以 epoch 秒接收调用方时间，用 UTC 近似（真正写在 fetcher 里用本地时间格式化）。
    Some(format!("@{}", now_epoch + ttl_sec))
}

/// 命中 TTL：hit 用 online_cache_ttl_days（0=长期），其余用 negative_ttl（下限 60）。
pub fn cache_ttl(status: &str, settings: &HashMap<String, String>) -> i64 {
    if status == "hit" {
        let days = parse_int_float(&settings.get("online_cache_ttl_days").cloned().unwrap_or_default(), 0);
        if days > 0 { days * 86400 } else { 0 }
    } else {
        parse_int_float(&settings.get("online_negative_ttl_sec").cloned().unwrap_or_default(), 21600).max(60)
    }
}

/// 限速器：任意两次发包间隔 ≥ rate_ms（对齐 _throttle，含 5 秒等待上限）。
pub struct Throttle {
    last: Mutex<Option<Instant>>,
}
impl Throttle {
    pub fn new() -> Self { Self { last: Mutex::new(None) } }
    /// 返回需要 sleep 的时长（调用方实际 sleep，便于单测）。
    pub fn wait_for(&self, rate_ms: i64) -> Duration {
        let interval = Duration::from_millis(rate_ms.max(0) as u64);
        let mut g = self.last.lock().unwrap();
        let wait = match *g {
            Some(last) => {
                let elapsed = last.elapsed();
                if elapsed < interval { interval - elapsed } else { Duration::ZERO }
            }
            None => Duration::ZERO,
        };
        *g = Some(Instant::now());
        wait.min(Duration::from_secs(5))
    }
    pub fn reset(&self) { *self.last.lock().unwrap() = None; }
}

/// 退避状态机：429/503 暂停一个窗口，其它错误整批熔断（对齐 search_online 保护逻辑）。
#[derive(Debug)]
pub struct Breaker {
    inner: Mutex<BreakerInner>,
}
#[derive(Debug)]
struct BreakerInner {
    blocked: bool,        // _ONLINE_BLOCKED
    paused_until: Option<Instant>, // _PAUSED_UNTIL
    error: String,        // _ONLINE_ERROR
}
impl Breaker {
    pub fn new() -> Self {
        Self { inner: Mutex::new(BreakerInner { blocked: false, paused_until: None, error: String::new() }) }
    }
    pub fn usable(&self, mode: &str) -> bool {
        let g = self.inner.lock().unwrap();
        let paused = g.paused_until.map(|t| Instant::now() < t).unwrap_or(false);
        !g.blocked && !paused && mode != "local_only"
    }
    pub fn is_paused(&self) -> bool {
        self.inner.lock().unwrap().paused_until.map(|t| Instant::now() < t).unwrap_or(false)
    }
    /// 429/503：暂停 backoff 秒（下限 30）。
    pub fn pause(&self, backoff_sec: i64, message: String) {
        let mut g = self.inner.lock().unwrap();
        g.paused_until = Some(Instant::now() + Duration::from_secs(backoff_sec.max(30) as u64));
        g.error = message;
    }
    /// 其它错误：整批熔断。
    pub fn block(&self, message: String) {
        let mut g = self.inner.lock().unwrap();
        g.blocked = true;
        g.error = message;
    }
    pub fn reset(&self) {
        let mut g = self.inner.lock().unwrap();
        g.blocked = false;
        g.paused_until = None;
        g.error = String::new();
    }
    pub fn error(&self) -> String { self.inner.lock().unwrap().error.clone() }
}

/// Bangumi 搜索 URL 拼装（对齐 search_online 的 quote(title, safe='') + params）。
pub fn search_url(base: &str, title: &str) -> String {
    let quoted = percent_encode(title);
    format!("{}/search/subject/{}?type=2&max_results=6&responseGroup=small", base.trim_end_matches('/'), quoted)
}

/// Python urllib.parse.quote(s, safe='')：RFC3986，保留 unreserved 字符。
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

/// 从 Bangumi 响应里挑第一个合格中文条目（对齐 search_online 的选择逻辑）。
pub fn pick_cn_hit(items: &[Value], title: &str) -> Option<Value> {
    let wanted = crate::season_hint(&nfkc(title));
    for it in items {
        let obj = match it.as_object() { Some(o) => o, None => continue };
        let cn = obj.get("name_cn").and_then(|v| v.as_str()).unwrap_or("").trim();
        if cn.is_empty() || !crate::has_cjk(cn) { continue; }
        let orig = obj.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        let season = crate::season_hint(cn)
            .or_else(|| crate::season_hint(orig))
            .or(Some(1));
        if wanted.is_some() && season != wanted { continue; }
        let mut m = Map::new();
        m.insert("title_cn".into(), json!(cn));
        m.insert("title_orig".into(), json!(orig));
        m.insert("aliases".into(), json!(vec![title.to_string()]));
        m.insert("bgm_id".into(), obj.get("id").cloned().unwrap_or(Value::Null));
        m.insert("season_no".into(), season.map(|n| json!(n)).unwrap_or(Value::Null));
        m.insert("source".into(), json!("online"));
        return Some(Value::Object(m));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults() {
        let s = HashMap::new();
        let c = OnlineConfig::from_settings(&s);
        assert_eq!(c.mode, "cache_first");
        assert_eq!(c.base, "https://api.bgm.tv");
        assert_eq!(c.rate_ms, 250);
        assert!(!c.is_local_only());
        let mut s2 = HashMap::new();
        s2.insert("metadata_source".into(), "local_only".into());
        s2.insert("bangumi_rate_ms".into(), "500.8".into());
        s2.insert("bangumi_base".into(), "https://bgm.example/".into());
        let c2 = OnlineConfig::from_settings(&s2);
        assert_eq!(c2.base, "https://bgm.example");
        assert_eq!(c2.rate_ms, 500);
        assert!(c2.is_local_only());
    }

    #[test]
    fn throttle_interval() {
        let t = Throttle::new();
        assert_eq!(t.wait_for(250), Duration::ZERO);
        let w = t.wait_for(250);
        assert!(w > Duration::ZERO && w <= Duration::from_millis(250));
    }

    #[test]
    fn breaker_states() {
        let b = Breaker::new();
        assert!(b.usable("cache_first"));
        b.block("timeout".into());
        assert!(!b.usable("cache_first"));
        b.reset();
        b.pause(10, "429".into());
        assert!(b.is_paused());
        assert!(!b.usable("cache_first"));
        b.reset();
        assert!(b.usable("local_only") == false);
    }

    #[test]
    fn cache_classify() {
        let mut row = Map::new();
        row.insert("status".into(), json!("miss"));
        assert_eq!(classify_row(Some(&row), "2026-01-01"), ScrapeState::Seen(None));
        row.insert("expires_at".into(), json!("2025-01-01"));
        assert_eq!(classify_row(Some(&row), "2026-01-01"), ScrapeState::Miss);
        assert_eq!(classify_row(None, "2026-01-01"), ScrapeState::Miss);
        row.remove("expires_at");
        row.insert("status".into(), json!("hit"));
        row.insert("title_cn".into(), json!("葬送的芙莉莲"));
        match classify_row(Some(&row), "2026-01-01") {
            ScrapeState::Seen(Some(e)) => assert_eq!(e["title_cn"], "葬送的芙莉莲"),
            _ => panic!("expected hit"),
        }
    }

    #[test]
    fn url_and_quote() {
        assert_eq!(percent_encode("哥布林杀手 S2"), "%E5%93%A5%E5%B8%83%E6%9E%97%E6%9D%80%E6%89%8B%20S2");
        assert_eq!(search_url("https://api.bgm.tv/", "测试"),
            "https://api.bgm.tv/search/subject/%E6%B5%8B%E8%AF%95?type=2&max_results=6&responseGroup=small");
    }

    #[test]
    fn ttl_rules() {
        let mut s = HashMap::new();
        assert_eq!(cache_ttl("hit", &s), 0);
        assert_eq!(cache_ttl("error", &s), 21600);
        s.insert("online_negative_ttl_sec".into(), "5".into());
        assert_eq!(cache_ttl("miss", &s), 60); // 下限 60
        s.insert("online_cache_ttl_days".into(), "7".into());
        assert_eq!(cache_ttl("hit", &s), 7 * 86400);
    }
}
