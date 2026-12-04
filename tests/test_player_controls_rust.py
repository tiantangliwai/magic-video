"""播放器控制条四个按钮的 Rust 实现契约。

用户反馈「上一集 / 下一集 / 调整倍速 / 全屏按钮都没有效果」。根因全是 Rust 迁移
缺口，且都属于「静态可读代码、真机才能验证效果」的一类——本测试用静态契约把
修复点钉死，防止后续改动又把投递链路删掉：

1. 内嵌后 PotPlayer 是 WS_CHILD，find_window(0) 找不到；控制链路必须带 embed 缓存 hwnd 回退。
2. player_speed 旧版只算 plan 不投按键，界面假成功；必须真的 post_key（复位 + N 次加速）。
3. player_control 的 fullscreen 没有 WM_COMMAND/状态码，必须走模拟按键通道。
4. 键位必须读用户自定义设置 pot_key_*，不能用 binding(action, None) 写死默认值。
5. 上一集/下一集换集走 playSmart → play_embedded（默认内嵌模式），必须有 Rust 实现。

真机效果无法离线对拍，靠 cargo test + 手动点击验证；这里只守「代码结构还在」。
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP_RS = ROOT / "rust" / "crates" / "magic-app" / "src" / "api.rs"
SYS_RS = ROOT / "rust" / "crates" / "magic-app" / "src" / "system_api.rs"
WIN_RS = ROOT / "rust" / "crates" / "magic-native" / "src" / "win32" / "potplayer_win.rs"


def api_src() -> str:
    return APP_RS.read_text(encoding="utf-8")


class PlayerControlsRustTests(unittest.TestCase):
    def test_pot_hwnd_helper_falls_back_to_embed_cached_hwnd(self):
        src = api_src()
        self.assertIn("fn pot_hwnd(&self)", src)
        # 必须从 embed 状态读 pot_hwnd，再传给 find_window —— 否则内嵌子窗口找不到。
        self.assertIn('embed::status_locked()', src)
        self.assertIn('"pot_hwnd"', src)
        self.assertIn('find_window(cached)', src)
        # player_control 必须改用 helper，而不是再写 find_window(0)。
        ctrl = src[src.find("fn player_control"):]
        ctrl = ctrl[:ctrl.find("fn play_target")]
        self.assertIn("self.pot_hwnd()", ctrl)

    def test_player_speed_actually_posts_keys(self):
        src = api_src()
        speed = src[src.find("fn player_speed"):]
        speed = speed[:speed.find("fn player_control")]
        # 必须投递复位键与加速键，而不是只算 plan 就返回 ok=true。
        self.assertIn('self.pot_key("reset_speed")', speed)
        self.assertIn('self.pot_key("faster")', speed)
        self.assertIn("win::post_key(hwnd", speed)
        self.assertIn("presses", speed)
        # 步进设置项名必须是 pot_speed_step（设置页写入的 key）。
        self.assertIn('"pot_speed_step"', speed)
        self.assertNotIn('get_setting(&path, "speed_step"', speed)

    def test_fullscreen_uses_key_channel(self):
        src = api_src()
        ctrl = src[src.find("fn player_control"):]
        ctrl = ctrl[:ctrl.find("fn play_target")]
        self.assertIn('"fullscreen"', ctrl)
        # fullscreen 只能走模拟按键，必须读 pot_key_fullscreen。
        self.assertIn('self.pot_key(action)', ctrl)

    def test_pot_key_reads_user_setting(self):
        src = api_src()
        helper = src[src.find("fn pot_key(&self"):]
        helper = helper[:helper.find("fn pot_hwnd")]
        self.assertIn('format!("pot_key_{}", action)', helper)
        self.assertIn("magic_db::get_setting", helper)
        self.assertIn("::binding(action, override_val.as_deref())", helper)
        # 不能再有 binding(action, None) 这种写死默认值的调用（排除注释行）。
        code_lines = [ln for ln in src.splitlines() if not ln.strip().startswith("//")]
        self.assertFalse(any("binding(action, None)" in ln for ln in code_lines))

    def test_play_embedded_is_implemented(self):
        src = api_src()
        self.assertIn("fn play_embedded(&self", src)
        self.assertIn("fn play_embedded_path(&self", src)
        self.assertIn("fn embed_play(&self", src)
        # 失败必须降级而不是报错，embedded=false 是预期分支。
        embedded = src[src.find("fn embed_play"):]
        embedded = embedded[:embedded.find("fn play_file")]
        self.assertIn('"fallback": true', embedded)
        self.assertIn("attach_locked", embedded)
        # 等窗口：PotPlayer 异步启动，必须短轮询。
        self.assertIn("Duration::from_secs(4)", embedded)
        # 换集时当前 PotPlayer 是内嵌子窗口，find_window(0) 找不到；必须走 pot_hwnd()
        # 带 embed 缓存回退，否则每次换集都超时降级、画面看似没切换。
        self.assertIn("self.pot_hwnd()", embedded)
        self.assertNotIn("find_window(0)", embedded)

    def test_fast_forward_uses_embed_cached_hwnd(self):
        src = SYS_RS.read_text(encoding="utf-8")
        ff = src[src.find("fn fast_forward"):]
        self.assertIn("embed::status_locked()", ff)
        self.assertIn("read_status(cached)", ff)
        self.assertIn("find_window(cached)", ff)

    def test_play_file_dispatches_numeric_id_not_as_str(self):
        """独立窗口模式下上一集/下一集换集无效的真因。

        前端 playSmart('id', file_id, fromStart) → call('play_file', 数字, bool)；
        Python 侧 play_file(file_id:int, from_start) 会先解析成路径。Rust 迁移时把
        play_file/play_external 合并，函数体却只读 as_str()——数字进来变空路径，
        报「视频文件不存在」，换集按钮看着没效果。修复：首参按类型分派，数字走
        play_target 解析；分派逻辑抽成纯函数 play_arg_kind 由 Rust 单测逐值断言。
        """
        src = api_src()
        # 分派纯函数必须存在，且数字分支判成 Id、字符串分支判成 Path。
        self.assertIn("enum PlayArg", src)
        self.assertIn("fn play_arg_kind(args: &[Value]) -> PlayArg", src)
        kind = src[src.find("fn play_arg_kind"):]
        kind = kind[:kind.find("#[cfg(test)]")]
        self.assertIn("Some(Value::Number(n))", kind)
        self.assertIn("PlayArg::Id", kind)
        self.assertIn("Some(Value::String(s))", kind)
        self.assertIn("PlayArg::Path", kind)
        # play_file 必须调用分派，不能再直接 as_str() 读首参。
        pf = src[src.find("fn play_file(&self"):]
        pf = pf[:pf.find("fn bluetooth_probe")]
        self.assertIn("play_arg_kind(args)", pf)
        self.assertIn("PlayArg::Id(file_id, from_start)", pf)
        self.assertIn("self.play_target(file_id, from_start)", pf)
        self.assertNotIn("args.first().and_then(|v| v.as_str())", pf)

    def test_post_key_uses_parametrized_message_builder(self):
        """post_key 必须用可单测的 virtual_key_post_args，不能再内联写死消息参数。

        用户实测「倍速/全屏点了没效果」的真因：旧版把 POT_SEND_VIRTUAL_KEY(0x5010)
        塞进 PostMessageW 的 msg 位置，写成 (0x5010, 0, vk)。PostMessageW 只要 hwnd
        有效就返回非 0，于是假成功、播放器毫无变化。参数顺序已由 magic-native 的
        Rust 单测 virtual_key_message_parameter_order_matches_python 锁定；这里守
        post_key 不能绕开这个纯函数再内联一次错误的参数。
        """
        src = WIN_RS.read_text(encoding="utf-8")
        self.assertIn("fn virtual_key_post_args(vk: u32)", src)
        self.assertIn("crate::potplayer::POT_SEND_VIRTUAL_KEY", src)
        pk = src[src.find("pub fn post_key(hwnd"):]
        pk = pk[:pk.find("let scan =")]
        self.assertIn("virtual_key_post_args(vk)", pk)
        # 不能再出现把 0x5010 直接当 msg 传的旧写法。
        self.assertNotIn("PostMessageW(\n                hwnd as *mut std::ffi::c_void,\n                0x5010", src)


if __name__ == "__main__":
    unittest.main()
