//! PotPlayer 纯函数层：对应 app/potplayer.py 中可离线对拍的部分。
//!
//! Win32 消息收发（find_window / send / send_key / control / apply_speed）依赖真实
//! 播放器窗口，留作需真机手测的后续切片；这里只做常量表、字符串/数值整形与决策。
use fancy_regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;

// ---- 常量表（逐字对齐 app/potplayer.py） ----
pub const WM_USER: i64 = 0x0400;
pub const POT_GET_VOLUME: i64 = 0x5000;
pub const POT_GET_TOTAL_TIME: i64 = 0x5002;
pub const POT_GET_PROGRESS_TIME: i64 = 0x5003;
pub const POT_GET_CURRENT_TIME: i64 = 0x5004;
pub const POT_SET_CURRENT_TIME: i64 = 0x5005;
pub const POT_GET_PLAY_STATUS: i64 = 0x5006;
pub const POT_SET_PLAY_STATUS: i64 = 0x5007;
pub const POT_SET_PLAY_ORDER: i64 = 0x5008;
pub const POT_SEND_VIRTUAL_KEY: i64 = 0x5010;
pub const WM_COMMAND: i64 = 0x0111;
pub const WM_KEYDOWN: i64 = 0x0100;
pub const WM_KEYUP: i64 = 0x0101;
pub const KEYUP_BITS: i64 = 0xC0000000;

/// WM_COMMAND 菜单命令码（对齐 app/potplayer.py::POT_CMD）。
pub const POT_CMD: &[(&str, i64)] = &[
    ("play_pause", 10014), ("play", 20001), ("pause", 20000), ("stop", 20002),
    ("prev", 10123), ("next", 10124),
    ("volume_up", 10035), ("volume_down", 10036), ("toggle_mute", 10037),
];

pub fn pot_cmd(action: &str) -> i64 {
    POT_CMD.iter().find(|(k, _)| *k == action).map(|(_, v)| *v).unwrap_or(0)
}

/// POT_SET_PLAY_STATUS 的通道 2 码：{play_pause:0, play:2, pause:1, stop:1}。
pub fn status_code(action: &str) -> Option<i64> {
    match action {
        "play_pause" => Some(0),
        "play" => Some(2),
        "pause" | "stop" => Some(1),
        _ => None,
    }
}

/// _ACTION_TARGET：目标状态哨兵（play_pause=None, play=2, pause=1, stop=-1）。
pub fn action_target(action: &str) -> Option<i64> {
    match action {
        "play_pause" => None,
        "play" => Some(2),
        "pause" => Some(1),
        "stop" => Some(-1),
        _ => return None,
    }
}

pub const SPEED_PRESETS: &[f64] = &[1.0, 1.25, 1.5, 2.0];

pub const VK_CODES: &[(&str, i64)] = &[
    ("SPACE", 0x20), ("ENTER", 0x0D), ("ESC", 0x1B), ("S", 0x53),
    ("C", 0x43), ("X", 0x58), ("Z", 0x5A), ("P", 0x50),
    ("LEFT", 0x25), ("UP", 0x26), ("RIGHT", 0x27), ("DOWN", 0x28),
    ("PAGEUP", 0x21), ("PAGEDOWN", 0x22),
];
pub const DEFAULT_KEY_BINDINGS: &[(&str, &str)] = &[
    ("play_pause", "SPACE"), ("stop", "S"), ("faster", "C"),
    ("slower", "X"), ("reset_speed", "Z"), ("fullscreen", "ENTER"),
];
pub const SPEED_STEPS: &[f64] = &[0.1, 0.25, 0.5];
pub const DEFAULT_SPEED_STEP: f64 = 0.25;

static MEDIA_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(.*?)\s+-\s+PotPlayer.*$").expect("media name regex"));

/// Python round(x) -> int（banker's rounding，half to even）。
pub fn py_round_int(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    let floor = x.floor();
    let frac = x - floor;
    if frac > 0.5 {
        floor as i64 + 1
    } else if frac < 0.5 {
        floor as i64
    } else {
        let f = floor as i64;
        if f % 2 == 0 { f } else { f + 1 }
    }
}

/// Python round(x, 2)：用十进制正确舍入（half-even on decimal repr），
/// 避免 x*100 二进制误差导致的 2.675 -> 2.68 偏差。
pub fn py_round2(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    format!("{:.2}", x).parse::<f64>().unwrap_or(0.0)
}

/// 从 'xxx.mkv - PotPlayer' 中取出媒体名。
pub fn parse_media_name(title: &str) -> String {
    match MEDIA_NAME_RE.captures(title).ok().flatten() {
        Some(caps) => caps.get(1).map(|m| m.as_str()).unwrap_or(title).trim().to_string(),
        None => title.trim().to_string(),
    }
}

/// 毫秒 -> HH:MM:SS。
pub fn format_seek(ms: i64) -> String {
    let total_seconds = (0.max(ms)) / 1000;
    let hours = total_seconds / 3600;
    let rest = total_seconds % 3600;
    let minutes = rest / 60;
    let seconds = rest % 60;
    format!("{:02}:{:02}:{:02}", hours, minutes, seconds)
}

/// 读一个动作的键位：设置值必须落在白名单里，否则用默认值。
/// override 为 None/空表示没有设置项（走默认）。
pub fn binding(action: &str, override_value: Option<&str>) -> String {
    let default = DEFAULT_KEY_BINDINGS.iter().find(|(k, _)| *k == action).map(|(_, v)| *v).unwrap_or("");
    if default.is_empty() {
        return String::new();
    }
    let raw = match override_value {
        Some(s) if !s.trim().is_empty() => s.trim().to_uppercase(),
        _ => default.to_string(),
    };
    if VK_CODES.iter().any(|(k, _)| *k == raw) { raw } else { default.to_string() }
}

/// 倍速快捷键步进：只认固定档位。
pub fn speed_step(override_value: Option<&str>) -> f64 {
    let value = override_value.and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(DEFAULT_SPEED_STEP);
    if SPEED_STEPS.contains(&value) { value } else { DEFAULT_SPEED_STEP }
}

/// 从 1.0 出发算要按几次加速键；步进到不了时返回最近可达值。
pub fn speed_plan(target: f64, step: f64) -> Value {
    if !target.is_finite() || target <= 0.0 || target > 4.0 {
        if !target.is_finite() {
            return json!({"ok": false, "error": "倍速必须是数字"});
        }
        return json!({"ok": false, "error": "倍速超出支持范围"});
    }
    let presses = 0.max(40.min(py_round_int((target - 1.0) / step)));
    let actual = py_round2(1.0 + presses as f64 * step);
    json!({
        "ok": true,
        "wanted": target,
        "actual": actual,
        "presses": presses,
        "step": step,
        "exact": (actual - target).abs() < 1e-6,
    })
}

/// self_check 的纯判定：0<=volume<=100 且 state in (-1,1,2)。
pub fn healthy(volume: i64, state_code: i64) -> bool {
    (0..=100).contains(&volume) && matches!(state_code, -1 | 1 | 2)
}

pub fn state_label(state_code: i64) -> &'static str {
    match state_code {
        -1 => "stopped",
        1 => "paused",
        2 => "playing",
        _ => "unknown",
    }
}

/// read_status 的数据整形（不含 Win32 往返；hwnd/healthy 由调用方传入）。
pub fn status_shape(title: &str, total: i64, position: i64, state_code: i64, hwnd: i64, is_healthy: bool) -> Value {
    let duration_ms = 0.max(total);
    let position_ms = if duration_ms != 0 {
        0.max(position.min(duration_ms))
    } else {
        0.max(position)
    };
    let percent = if duration_ms != 0 {
        py_round2(position_ms as f64 / duration_ms as f64 * 100.0)
    } else {
        0.0
    };
    json!({
        "available": true,
        "hwnd": hwnd,
        "title": title,
        "media_name": parse_media_name(title),
        "position_ms": position_ms,
        "duration_ms": duration_ms,
        "state": state_label(state_code),
        "state_code": state_code,
        "percent": percent,
        "healthy": is_healthy,
    })
}

/// 启动参数构造（不含子进程创建）。
pub fn play_args(exe: &str, path: &str, position_ms: i64, use_current: bool) -> Vec<String> {
    let mut args = vec![exe.to_string(), path.to_string()];
    if position_ms > 1000 {
        args.push(format!("/seek={}", format_seek(position_ms)));
    }
    if use_current {
        args.push("/current".to_string());
    }
    args.push("/autoplay".to_string());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_constants() {
        assert_eq!(WM_COMMAND, 0x0111);
        assert_eq!(pot_cmd("play_pause"), 10014);
        assert_eq!(pot_cmd("next"), 10124);
        assert_eq!(pot_cmd("unknown"), 0);
    }

    #[test]
    fn control_plan_mapping() {
        assert_eq!(status_code("play_pause"), Some(0));
        assert_eq!(status_code("play"), Some(2));
        assert_eq!(status_code("stop"), Some(1));
        assert_eq!(status_code("bogus"), None);
        assert_eq!(action_target("stop"), Some(-1));
        assert_eq!(action_target("play_pause"), None);
        assert_eq!(SPEED_PRESETS, &[1.0, 1.25, 1.5, 2.0]);
    }
}
