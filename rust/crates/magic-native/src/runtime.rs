//! 运行形态与进程启动命令：对应 app/runtime.py 的纯函数部分。
//!
//! 路径解析（sys.executable / __file__ / pythonw 是否存在）属于宿主环境，
//! 由调用方解析成字符串传入；本模块只做「拼命令」的纯逻辑，便于跨语言对拍。
use serde_json::Value;

fn join(root: &str, name: &str) -> String {
    if root.is_empty() {
        return name.to_string();
    }
    if root.ends_with('/') || root.ends_with('\\') {
        return format!("{}{}", root, name);
    }
    // Python pathlib 在 Windows 上用反斜杠拼接；本软件是 Windows 桌面应用。
    if root.contains('\\') {
        format!("{}\\{}", root, name)
    } else {
        format!("{}/{}", root, name)
    }
}

/// 打开主窗口的命令（frozen/源码两形态）。
pub fn main_command(frozen: bool, exe: &str, pythonw: &str, root: &str) -> Vec<String> {
    if frozen {
        vec![exe.to_string()]
    } else {
        vec![pythonw.to_string(), join(root, "run.py")]
    }
}

/// 启动托盘守护进程的命令。
pub fn daemon_command(frozen: bool, exe: &str, pythonw: &str, root: &str) -> Vec<String> {
    if frozen {
        vec![exe.to_string(), "--daemon".to_string()]
    } else {
        vec![pythonw.to_string(), join(root, "daemon.py")]
    }
}

/// 启动远程服务的命令。token/host/port 刻意不进 cmdline。
pub fn remote_command(frozen: bool, exe: &str, pythonw: &str) -> Vec<String> {
    if frozen {
        vec![exe.to_string(), "--remote-server".to_string()]
    } else {
        vec![pythonw.to_string(), "-m".to_string(), "app.remote_server".to_string()]
    }
}

/// 把命令数组转成注册表 Run 项可用的字符串（逐段加引号）。
pub fn command_line(parts: &[String]) -> String {
    parts.iter().map(|p| format!("\"{}\"", p)).collect::<Vec<_>>().join(" ")
}

/// 开机自启命令 = command_line(daemon_command)。
pub fn autostart_command(frozen: bool, exe: &str, pythonw: &str, root: &str) -> String {
    command_line(&daemon_command(frozen, exe, pythonw, root))
}

pub fn from_json(v: &Value) -> Vec<String> {
    match v {
        Value::Array(items) => items.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect(),
        _ => Vec::new(),
    }
}
