//! 真 Win32 封装层（阶段 5 第二批）。
//!
//! 与同 crate 第一批的纯逻辑不同，这里的函数调用真实 Windows API，行为依赖桌面
//! 环境 / 第三方窗口 / 驱动，**无法离线对拍**，只能编译级验证 + 真机手测。
//! 因此：
//!   - 全部只在显式调用时执行 Win32，无任何模块初始化副作用；
//!   - 任何失败静默降级（返回 ok=False / 空结果），绝不假装成功；
//!   - 不接生产切流（纯 Python 仍是默认），本批仅沉淀已编译验证的 Rust 实现。
//!
//! 非 Windows 平台：整个模块导出安全降级实现（返回不可用结果）。
pub mod dwm;
pub mod embed;
pub mod instance;
pub mod potplayer_win;
pub mod registry;
pub mod shell;

/// 当前是否编译为 Windows 目标。
pub fn is_windows() -> bool {
    cfg!(windows)
}
