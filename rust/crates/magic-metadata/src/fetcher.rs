//! Bangumi 网络抓取（任务 56）：ureq 3.x，短超时 + 可配代理 + UA。
//! 对齐 metadata.search_online 的 requests.get(timeout=(1.5,3.0)) 行为。
//! 不在此处做限速/退避/缓存（由 online 状态机负责），这里只发一次请求并分类结果。

use serde_json::Value;
use std::time::Duration;
use ureq::config::Config;
use ureq::{Agent, Proxy};

use crate::online::{self, OnlineConfig, USER_AGENT};

/// 请求结果分类（对齐 search_online 的异常分支）。
#[derive(Debug)]
pub enum FetchOutcome {
    /// 成功 JSON（resp.json()）
    Ok(Value),
    /// 429/503 限流 → 退避一个窗口
    RateLimited(u16),
    /// 其它 HTTP 错误 → 整批熔断
    HttpError(u16, String),
    /// 超时/断网/DNS → 整批熔断
    NetworkError(String),
}

/// 构造带代理+超时的 Agent。
fn agent_for(cfg: &OnlineConfig) -> Result<Agent, String> {
    let mut builder = Config::builder()
        .timeout_connect(Some(Duration::from_millis(1500)))
        .timeout_per_read(Some(Duration::from_millis(3000)));
    if !cfg.proxy.is_empty() {
        let proxy = Proxy::new(&cfg.proxy).map_err(|e| format!("代理配置无效：{e}"))?;
        builder = builder.proxy(Some(proxy));
    }
    Ok(Agent::new_with_config(builder.build()))
}

/// 执行一次 Bangumi 搜索（不做缓存/限速，由调用方负责）。
pub fn search_subject(cfg: &OnlineConfig, title: &str) -> FetchOutcome {
    let url = online::search_url(&cfg.base, title);
    let agent = match agent_for(cfg) {
        Ok(a) => a,
        Err(e) => return FetchOutcome::NetworkError(e),
    };
    let resp = agent
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .call();
    let mut resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(code)) => {
            let msg = format!("HTTP {code}");
            if code == 429 || code == 503 {
                return FetchOutcome::RateLimited(code);
            }
            return FetchOutcome::HttpError(code, msg);
        }
        Err(ureq::Error::Timeout(e)) => return FetchOutcome::NetworkError(format!("请求超时：{e}")),
        Err(ureq::Error::Io(e)) => return FetchOutcome::NetworkError(classify_io(&e)),
        Err(e) => return FetchOutcome::NetworkError(format!("ureq::Error: {e}")),
    };
    let body = match resp.body_mut().read_to_string() {
        Ok(b) => b,
        Err(e) => return FetchOutcome::NetworkError(format!("读取响应失败：{e}")),
    };
    match serde_json::from_str::<Value>(&body) {
        Ok(v) => FetchOutcome::Ok(v),
        Err(e) => FetchOutcome::NetworkError(format!("JSON 解析失败：{e}")),
    }
}

/// IO 错误分类（对齐 requests 的 Timeout/ConnectionError 文案）。
fn classify_io(e: &std::io::Error) -> String {
    let s = e.to_string();
    let lower = s.to_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        format!("请求超时：{s}")
    } else if lower.contains("dns") || lower.contains("resolve") {
        format!("DNS 解析失败：{s}")
    } else {
        format!("连接失败：{s}")
    }
}

/// 从响应 JSON 里取 list 数组（对齐 search_online 的 data.get("list"/"subjects"/"data")）。
pub fn extract_items(data: &Value) -> Option<Vec<Value>> {
    let v = if let Some(obj) = data.as_object() {
        obj.get("list")
            .or_else(|| obj.get("subjects"))
            .or_else(|| obj.get("data"))
            .cloned()
            .unwrap_or(Value::Null)
    } else {
        data.clone()
    };
    match v {
        Value::Array(a) => Some(a),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_shapes() {
        assert_eq!(extract_items(&json!({"list": [1, 2]})), Some(vec![json!(1), json!(2)]));
        assert_eq!(extract_items(&json!({"subjects": []})), Some(vec![]));
        assert_eq!(extract_items(&json!({"data": [3]})), Some(vec![json!(3)]));
        assert_eq!(extract_items(&json!([4])), Some(vec![json!(4)]));
        assert_eq!(extract_items(&json!({"other": 1})), None);
    }
}
