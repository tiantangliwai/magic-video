//! JS bridge：用 wry IPC 模拟 pywebview 的 window.pywebview.api[name](...) Promise 契约。
//! app.js 的 call() 是唯一收敛点（web/app.js:127-132），此处 shim 让 app.js 零改动。

/// 注入到页面、在任何脚本之前执行的初始化脚本。
/// - 建立 window.pywebview.api 的 Proxy，任意方法名都转成一次 IPC 请求。
/// - 请求携带自增 id，Rust 侧处理完用 __magic_resolve(id, ok, value) 回调。
/// - 派发 pywebviewready，让 app.js:4042 的 init 正常触发（对照 pwa.js:234）。
pub fn init_script() -> &'static str {
    r#"
(function () {
  if (window.__MAGIC_BRIDGE_READY__) return;
  window.__MAGIC_BRIDGE_READY__ = true;
  var seq = 0;
  var pending = Object.create(null);
  window.__magic_resolve = function (id, ok, value) {
    var p = pending[id];
    if (!p) return;
    delete pending[id];
    if (ok) p.resolve(value); else p.reject(new Error(String(value)));
  };
  var api = new Proxy({}, {
    get: function (_t, name) {
      if (typeof name !== 'string') return undefined;
      return function () {
        var args = Array.prototype.slice.call(arguments);
        var id = ++seq;
        return new Promise(function (resolve, reject) {
          pending[id] = { resolve: resolve, reject: reject };
          try {
            window.ipc.postMessage(JSON.stringify({ __magic_id: id, name: name, args: args }));
          } catch (e) {
            delete pending[id];
            reject(e);
          }
        });
      };
    }
  });
  window.pywebview = { api: api };
  window.dispatchEvent(new Event('pywebviewready'));
})();
"#
}

/// IPC 请求：JS 侧发来的 JSON。
#[derive(Debug, serde::Deserialize)]
pub struct IpcRequest {
    #[serde(rename = "__magic_id")]
    pub id: u64,
    pub name: String,
    pub args: Vec<serde_json::Value>,
}

/// 解析 IPC body，失败返回 None。
pub fn parse_request(body: &str) -> Option<IpcRequest> {
    serde_json::from_str(body).ok()
}

/// 生成回调 JS：eval 到页面里 resolve/reject 对应 Promise。
/// value 必须是合法 JSON；用 JSON 编码避免字符串转义破坏脚本。
pub fn resolve_script(id: u64, ok: bool, value: &serde_json::Value) -> String {
    let v = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    format!("window.__magic_resolve({id}, {}, {v});", if ok { "true" } else { "false" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_resolve() {
        let req = parse_request(r#"{"__magic_id":7,"name":"get_stats","args":[1,"x"]}"#).unwrap();
        assert_eq!(req.id, 7);
        assert_eq!(req.name, "get_stats");
        assert_eq!(req.args.len(), 2);
        let s = resolve_script(7, true, &serde_json::json!({"ok": true}));
        assert_eq!(s, r#"window.__magic_resolve(7, true, {"ok":true});"#);
        let s = resolve_script(8, false, &serde_json::json!("boom"));
        assert_eq!(s, r#"window.__magic_resolve(8, false, "boom");"#);
    }

    #[test]
    fn init_script_has_contract() {
        let s = init_script();
        assert!(s.contains("window.pywebview"));
        assert!(s.contains("window.ipc.postMessage"));
        assert!(s.contains("pywebviewready"));
        assert!(s.contains("__magic_resolve"));
    }
}
