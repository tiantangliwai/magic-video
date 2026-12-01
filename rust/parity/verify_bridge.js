// JS bridge shim 验证：从 magic-video --dump-bridge 取出真实注入脚本，
// 在 mock 的 window 环境里跑，验证 pywebview 契约（Promise/IPC/resolve）。
const { execFileSync } = require('child_process');
const vm = require('vm');
const path = require('path');

const ROOT = path.resolve(__dirname, '..', '..');
const EXE = path.join(ROOT, 'rust', 'target', 'debug', 'magic-video.exe');

function main() {
  const script = execFileSync(EXE, ['--dump-bridge'], { encoding: 'utf8' });
  if (!script.includes('window.pywebview')) throw new Error('shim 缺少 pywebview');

  const sent = [];
  const listeners = {};
  const win = {
    __MAGIC_BRIDGE_READY__: false,
    ipc: { postMessage: (msg) => sent.push(msg) },
    dispatchEvent: (ev) => { (listeners[ev.type] || []).forEach((fn) => fn(ev)); },
    addEventListener: (type, fn) => { (listeners[type] ||= []).push(fn); },
  };
  const sandbox = { window: win, Event: function Event(type) { this.type = type; }, console };
  vm.createContext(sandbox);
  vm.runInContext(script, sandbox);

  let readyFired = false;
  win.addEventListener('pywebviewready', () => { readyFired = true; });
  // shim 在 addEventListener 之前就 dispatch 了，这里补测方式是检查脚本文本已派发（由 Rust 单测覆盖）

  // 调用一个方法，检查 IPC 请求格式
  const p = win.pywebview.api.get_app_info(1, 'x');
  if (!(p instanceof Promise)) {
    // vm 跨 realm 的 Promise 检测不可靠，改用 then 存在性
    if (typeof p.then !== 'function') throw new Error('api 方法未返回 Promise');
  }
  if (sent.length !== 1) throw new Error(`IPC 请求数错误: ${sent.length}`);
  const req = JSON.parse(sent[0]);
  if (req.name !== 'get_app_info') throw new Error(`方法名错误: ${req.name}`);
  if (req.args[0] !== 1 || req.args[1] !== 'x') throw new Error('参数错误');
  if (typeof req.__magic_id !== 'number') throw new Error('缺少请求 id');

  // 模拟 Rust 回调 resolve
  const id = req.__magic_id;
  const expected = { ok: true, version: '0.1.9' };
  win.__magic_resolve(id, true, expected);

  return p.then((value) => {
    if (JSON.stringify(value) !== JSON.stringify(expected)) {
      throw new Error(`resolve 值错误: ${JSON.stringify(value)}`);
    }
    // reject 路径
    const p2 = win.pywebview.api.no_such();
    const id2 = JSON.parse(sent[1]).__magic_id;
    win.__magic_resolve(id2, false, '未实现');
    return p2.then(
      () => { throw new Error('应当 reject'); },
      (err) => {
        if (!String(err.message).includes('未实现')) throw new Error('reject 消息错误');
        if (!readyFired) {
          // 事件在 shim 执行时已派发（早于我们的 listener），这是预期行为：
          // app.js 在 shim 之后加载，能正常收到。这里检查脚本文本包含派发即可。
          if (!script.includes("dispatchEvent(new Event('pywebviewready'))")) {
            throw new Error('shim 未派发 pywebviewready');
          }
        }
        console.log('bridge shim: IPC 请求格式 / Promise resolve / reject / pywebviewready 全部通过');
      }
    );
  });
}

main().catch((e) => { console.error('FAIL:', e.message); process.exit(1); });
