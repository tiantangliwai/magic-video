//! magic-bridge：阶段 6 API 桥接层的纯契约底座。
//!
//! 复刻 app/remote_server.py 的白名单、脱敏与 call_api 封装语义——全部可离线对拍。
//! 实际业务方法执行仍由 Python sidecar 承担（Api 类 127 方法 + 大量业务模块尚未迁移），
//! 本 crate 提供统一 `bridge(name,args)` 通道的**安全边界与响应契约**，默认不切流。
pub mod allowlist;
pub mod contract;
pub mod sanitize;

#[cfg(feature = "python")]
pub mod python;
