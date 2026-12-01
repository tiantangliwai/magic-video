//! magic-native：Windows 原生层第一批（纯逻辑底座）。
//!
//! 范围：runtime 命令构造、potplayer 纯函数、bluetooth 探测判定、file_ops 安全
//! 校验、theme 状态与常量——全部可离线跨语言对拍。
//! 真 Win32 调用（CreateMutexW / DwmSetWindowAttribute / SHFileOperationW /
//! PostMessageW / PyCaw COM）依赖真实桌面环境，留作需真机手测的后续切片。
pub mod bluetooth;
pub mod constants;
#[cfg(windows)]
pub mod dialog;
pub mod fileops;
pub mod potplayer;
pub mod runtime;
pub mod theme;
pub mod win32;

#[cfg(feature = "python")]
pub mod python;
