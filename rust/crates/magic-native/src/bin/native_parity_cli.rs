//! magic-native 对拍 CLI：每行一条 JSON 操作，输出一行 {"result": ...} 或 {"error": ...}。
//! 只做纯逻辑，不触碰任何真实系统状态（注册表 / 音频设备 / 窗口 / 文件）。
use magic_native::{bluetooth, constants, fileops, potplayer, runtime, theme};
use serde_json::{json, Value};
use std::io::{self, BufRead};

fn arg_str(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing string arg: {}", key))
}

fn arg_opt_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn arg_bool(v: &Value, key: &str) -> Result<bool, String> {
    v.get(key).and_then(Value::as_bool).ok_or_else(|| format!("missing bool arg: {}", key))
}

fn arg_i64(v: &Value, key: &str) -> Result<i64, String> {
    v.get(key).and_then(Value::as_i64).ok_or_else(|| format!("missing int arg: {}", key))
}

fn arg_isize(v: &Value, key: &str) -> Result<isize, String> {
    Ok(arg_i64(v, key)? as isize)
}

fn arg_i32(v: &Value, key: &str) -> Result<i32, String> {
    Ok(arg_i64(v, key)? as i32)
}

fn arg_f64(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key).and_then(Value::as_f64).ok_or_else(|| format!("missing float arg: {}", key))
}

fn run_op(v: &Value) -> Result<Value, String> {
    let op = arg_str(v, "op")?;
    match op.as_str() {
        // ---- 常量表（供 Python 逐项对拍） ----
        "constants" => {
            let mut exts: Vec<&str> = fileops::VIDEO_EXTS.to_vec();
            exts.sort();
            let mut blocked: Vec<&str> = fileops::BLOCKED_PARTS.to_vec();
            blocked.sort();
            Ok(json!({
            "MUTEX_NAME": constants::MUTEX_NAME,
            "DAEMON_MUTEX_NAME": constants::DAEMON_MUTEX_NAME,
            "WINDOW_TITLE": constants::WINDOW_TITLE,
            "ERROR_ALREADY_EXISTS": constants::ERROR_ALREADY_EXISTS,
            "SW_RESTORE": constants::SW_RESTORE,
            "SMTO_ABORTIFHUNG": constants::SMTO_ABORTIFHUNG,
            "WM_USER": potplayer::WM_USER,
            "POT_GET_TOTAL_TIME": potplayer::POT_GET_TOTAL_TIME,
            "POT_GET_CURRENT_TIME": potplayer::POT_GET_CURRENT_TIME,
            "POT_GET_PLAY_STATUS": potplayer::POT_GET_PLAY_STATUS,
            "POT_SET_CURRENT_TIME": potplayer::POT_SET_CURRENT_TIME,
            "POT_SET_PLAY_STATUS": potplayer::POT_SET_PLAY_STATUS,
            "POT_SEND_VIRTUAL_KEY": potplayer::POT_SEND_VIRTUAL_KEY,
            "VK_CODES": potplayer::VK_CODES,
            "DEFAULT_KEY_BINDINGS": potplayer::DEFAULT_KEY_BINDINGS,
            "SPEED_STEPS": potplayer::SPEED_STEPS,
            "DEFAULT_SPEED_STEP": potplayer::DEFAULT_SPEED_STEP,
            "DWMWA_USE_IMMERSIVE_DARK_MODE": theme::DWMWA_USE_IMMERSIVE_DARK_MODE,
            "DWMWA_USE_IMMERSIVE_DARK_MODE_OLD": theme::DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
            "DWMWA_BORDER_COLOR": theme::DWMWA_BORDER_COLOR,
            "DWMWA_CAPTION_COLOR": theme::DWMWA_CAPTION_COLOR,
            "DWMWA_TEXT_COLOR": theme::DWMWA_TEXT_COLOR,
            "DWMWA_COLOR_DEFAULT": theme::DWMWA_COLOR_DEFAULT,
            "DARK_CAPTION": theme::DARK_CAPTION,
            "DARK_BORDER": theme::DARK_BORDER,
            "DARK_TEXT": theme::DARK_TEXT,
            "DISABLED": bluetooth::DISABLED,
            "SWITCHED": bluetooth::SWITCHED,
            "ACTIVE": bluetooth::ACTIVE,
            "LINK_DOWN": bluetooth::LINK_DOWN,
            "NOT_FOUND": bluetooth::NOT_FOUND,
            "ERROR": bluetooth::ERROR,
            "VIDEO_EXTS": exts,
            "BLOCKED_PARTS": blocked,
        }))
        }
        // ---- runtime ----
        "main_command" => Ok(json!(runtime::main_command(
            arg_bool(v, "frozen")?,
            &arg_str(v, "exe")?,
            &arg_str(v, "pythonw")?,
            &arg_str(v, "root")?,
        ))),
        "daemon_command" => Ok(json!(runtime::daemon_command(
            arg_bool(v, "frozen")?,
            &arg_str(v, "exe")?,
            &arg_str(v, "pythonw")?,
            &arg_str(v, "root")?,
        ))),
        "remote_command" => Ok(json!(runtime::remote_command(
            arg_bool(v, "frozen")?,
            &arg_str(v, "exe")?,
            &arg_str(v, "pythonw")?,
        ))),
        "command_line" => Ok(json!(runtime::command_line(&runtime::from_json(
            v.get("parts").unwrap_or(&Value::Null)
        )))),
        "autostart_command" => Ok(json!(runtime::autostart_command(
            arg_bool(v, "frozen")?,
            &arg_str(v, "exe")?,
            &arg_str(v, "pythonw")?,
            &arg_str(v, "root")?,
        ))),
        // ---- potplayer ----
        "py_round_int" => Ok(json!(potplayer::py_round_int(arg_f64(v, "x")?))),
        "py_round2" => Ok(json!(potplayer::py_round2(arg_f64(v, "x")?))),
        "parse_media_name" => Ok(json!(potplayer::parse_media_name(&arg_str(v, "title")?))),
        "format_seek" => Ok(json!(potplayer::format_seek(arg_i64(v, "ms")?))),
        "binding" => Ok(json!(potplayer::binding(
            &arg_str(v, "action")?,
            arg_opt_str(v, "override"),
        ))),
        "speed_step" => Ok(json!(potplayer::speed_step(arg_opt_str(v, "override")))),
        "speed_plan" => {
            // Python 侧 speed_plan("abc") 走 float() 抛错分支 -> "倍速必须是数字"。
            let target = match v.get("target") {
                Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
                Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
                _ => f64::NAN,
            };
            Ok(potplayer::speed_plan(target, arg_f64(v, "step")?))
        }
        "healthy" => Ok(json!(potplayer::healthy(arg_i64(v, "volume")?, arg_i64(v, "state")?))),
        "state_label" => Ok(json!(potplayer::state_label(arg_i64(v, "state")?))),
        "status_shape" => Ok(potplayer::status_shape(
            &arg_str(v, "title")?,
            arg_i64(v, "total")?,
            arg_i64(v, "position")?,
            arg_i64(v, "state")?,
            arg_i64(v, "hwnd")?,
            arg_bool(v, "healthy")?,
        )),
        "play_args" => Ok(json!(potplayer::play_args(
            &arg_str(v, "exe")?,
            &arg_str(v, "path")?,
            arg_i64(v, "position_ms")?,
            arg_bool(v, "use_current")?,
        ))),
        // ---- bluetooth ----
        "is_render_endpoint" => Ok(json!(bluetooth::is_render_endpoint(&arg_str(v, "id")?))),
        "configured_name" => Ok(json!(bluetooth::configured_name(arg_opt_str(v, "value")))),
        "error_result" => Ok(bluetooth::error_result(&arg_str(v, "exc")?)),
        "probe" => {
            let target = arg_str(v, "target")?;
            let default_id = arg_str(v, "default_id")?;
            let devices: Vec<bluetooth::Device> = v
                .get("devices")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(bluetooth::Device::from_json).collect())
                .unwrap_or_default();
            Ok(bluetooth::probe_with(&target, &devices, &default_id))
        }
        // ---- fileops ----
        "is_safe_video_path" => {
            let (ok, reason) = fileops::is_safe_video_path(arg_opt_str(v, "path"));
            Ok(json!([ok, reason]))
        }
        "is_safe_directory" => {
            let roots: Vec<String> = v
                .get("roots")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            let (ok, reason) = fileops::is_safe_directory(
                arg_opt_str(v, "path"),
                &roots,
                arg_bool(v, "exists")?,
            );
            Ok(json!([ok, reason]))
        }
        // ---- theme ----
        "is_dark" => Ok(json!(theme::is_dark(arg_opt_str(v, "theme")))),
        "unsupported" => Ok(theme::unsupported()),
        "no_window" => Ok(theme::no_window()),
        "apply_result" => Ok(theme::apply_result(
            arg_bool(v, "enabled")?,
            arg_bool(v, "dark")?,
            arg_i64(v, "hwnd")?,
        )),
        // ---- 真 Win32（仅供真机手测，绝不进 parity 脚本） ----
        "win32_is_windows" => Ok(json!(magic_native::win32::is_windows())),
        "win32_guard" => Ok(magic_native::win32::instance::guard_result()),
        "win32_acquire" => Ok(json!(magic_native::win32::instance::acquire())),
        "win32_acquire_daemon" => Ok(json!(magic_native::win32::instance::acquire_daemon())),
        "win32_activate" => Ok(json!(magic_native::win32::instance::activate_existing(
            arg_opt_str(v, "title").unwrap_or(magic_native::win32::instance::WINDOW_TITLE)
        ))),
        "win32_registry_status" => Ok(magic_native::win32::registry::status_result(&arg_str(v, "command")?)),
        "win32_registry_enable" => Ok(magic_native::win32::registry::enable_result(&arg_str(v, "command")?)),
        "win32_registry_disable" => Ok(magic_native::win32::registry::disable_result()),
        "win32_dwm_apply" => Ok(magic_native::win32::dwm::apply(arg_isize(v, "hwnd")?, arg_bool(v, "dark")?)),
        "win32_trash" => Ok(magic_native::win32::shell::trash_result(&arg_str(v, "path")?)),
        "win32_find_window" => Ok(magic_native::win32::potplayer_win::find_result(arg_isize(v, "cached")?)),
        "win32_window_title" => Ok(json!(magic_native::win32::potplayer_win::window_title(arg_isize(v, "hwnd")?))),
        "win32_send" => Ok(magic_native::win32::potplayer_win::send_result(
            arg_isize(v, "hwnd")?, arg_i64(v, "code")? as u32, arg_i64(v, "lparam").unwrap_or(0) as isize,
        )),
        "win32_find_main" => Ok(json!(magic_native::win32::embed::find_main_window(
            arg_bool(v, "require_visible").unwrap_or(true)
        ))),
        "win32_embed_attach" => Ok(magic_native::win32::embed::attach_locked(
            arg_isize(v, "pot")?, arg_isize(v, "main")?,
            [arg_i32(v, "x")?, arg_i32(v, "y")?, arg_i32(v, "w")?, arg_i32(v, "h")?],
        )),
        "win32_embed_detach" => Ok(magic_native::win32::embed::detach_locked()),
        "win32_embed_status" => Ok(magic_native::win32::embed::status_locked()),
        _ => Err(format!("unknown op: {}", op)),
    }
}

fn main() {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                println!("{}", json!({"error": format!("read line: {}", e)}));
                continue;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                println!("{}", json!({"error": format!("parse json: {}", e)}));
                continue;
            }
        };
        match run_op(&parsed) {
            Ok(result) => println!("{}", json!({"result": result})),
            Err(e) => println!("{}", json!({"error": e})),
        }
    }
}
