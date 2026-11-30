//! 调用契约：逐字复刻 app/remote_server.py::call_api(L136-156) 的封装语义。
//! 实际业务方法执行由调用方（Python sidecar / 未来 Rust 实现）注入；本模块只做
//! 白名单校验、方法存在性、脱敏、异常分类与 {ok,result,error} 封装——全部可离线对拍。
use crate::{allowlist, sanitize};
use serde_json::{json, Value};

/// 白名单校验 + 方法实现判定。
/// 返回 Ok(()) 或 Python 同款错误消息。
pub fn authorize(name: &str, implemented: bool) -> Result<(), String> {
    if !allowlist::is_allowed(name) {
        return Err(format!("方法未授权或不存在：{}", name));
    }
    if !implemented {
        return Err(format!("方法未实现：{}", name));
    }
    Ok(())
}

/// 成功封装：按方法名脱敏后包成 {"ok": true, "result": ...}。
pub fn wrap_result(name: &str, result: Value) -> Value {
    let final_result = sanitize::sanitize(name, &result).unwrap_or(result);
    json!({"ok": true, "result": final_result})
}

/// 异常封装：对齐 Python 的 TypeError 与普通 Exception 两种前缀。
pub fn wrap_type_error(detail: &str) -> Value {
    json!({"ok": false, "error": format!("参数不匹配：{}", detail)})
}

pub fn wrap_exception(detail: &str) -> Value {
    json!({"ok": false, "error": format!("调用失败：{}", detail)})
}

pub fn wrap_authorize_error(msg: &str) -> Value {
    json!({"ok": false, "error": msg})
}

/// 完整桥接封装：给定方法名、白名单内是否实现、以及一个返回 Result<Value, ErrorKind> 的
/// 执行结果，产出与 Python call_api 同构的响应。
///
/// ErrorKind: "type" -> 参数不匹配前缀；其它 -> 调用失败前缀。
pub fn bridge_call(
    name: &str,
    implemented: bool,
    exec_result: Result<Value, (String, String)>,
) -> Value {
    if let Err(msg) = authorize(name, implemented) {
        return wrap_authorize_error(&msg);
    }
    match exec_result {
        Ok(v) => wrap_result(name, v),
        Err((kind, detail)) => {
            if kind == "type" { wrap_type_error(&detail) } else { wrap_exception(&detail) }
        }
    }
}
