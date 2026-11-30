//! 单实例与 potplayer 常量表：对应 app/single_instance.py 顶部常量。
//! CreateMutexW / FindWindowW 等 Win32 调用是真机切片，这里只导出可与 Python 对拍的常量。
pub const MUTEX_NAME: &str = "Local\\MagicVideo_SingleInstance_v1";
pub const DAEMON_MUTEX_NAME: &str = "Local\\MagicVideo_Daemon_v1";
pub const WINDOW_TITLE: &str = "Magic Video";
pub const ERROR_ALREADY_EXISTS: i64 = 183;
pub const SW_RESTORE: i64 = 9;
pub const SMTO_ABORTIFHUNG: i64 = 0x0002;
