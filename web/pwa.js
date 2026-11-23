/*!
 * Magic Video · iPhone PWA 桥接层
 *
 * 桌面端 app.js 只认 window.pywebview.api（见 app.js:125-132 的 call()）。
 * 这个文件在浏览器 / PWA 下伪造同名对象，把调用转发到 HTTP /api/bridge，
 * 并对「原生专属」能力做本地降级——从而让 3941 行 app.js 主体零改动复用。
 *
 * 必须在 app.js 之前同步加载（index.html 中用普通 <script>，无 defer/async）：
 * app.js:3941 在 apiReady() 为真时立即 init()，所以这里要同步把 api 建好。
 */
(function () {
  'use strict';
  // 只在远程 PWA 服务注入的环境里激活；桌面 pywebview / 本地 file:// 一律不接管。
  // 由 remote_server 在返回 index.html 时注入 <meta name="magic-pwa" content="1">。
  if (document.querySelector('meta[name="magic-pwa"]') === null) return;
  if (window.pywebview && window.pywebview.api && !window.__MAGIC_PWA_SERVED__) return;

  var qs = new URLSearchParams(location.search);
  var token = qs.get('token') || sessionStorage.getItem('mv_token') || '';
  if (qs.get('token')) sessionStorage.setItem('mv_token', token);
  window.__MV_TOKEN = token;

  // 首屏主题：URL 参数优先，其次上次会话里保存的，避免闪白。
  var theme = qs.get('theme');
  if (theme !== 'dark' && theme !== 'light') theme = sessionStorage.getItem('mv_theme') || 'light';
  document.documentElement.setAttribute('data-theme', theme);

  // 把原生专属、窗口相关的方法在浏览器端降级；其余一律走通用 bridge。
  var ok = function (extra) { return Object.assign({ ok: true }, extra || {}); };
  var unsupported = function (name) {
    return Promise.resolve({ ok: false, error: 'iPhone 上暂不支持：' + name });
  };

  // 点击播放 → 跳到独立播放页（含 <video> + 断点上报），不启动 PotPlayer。
  function gotoPlayer(fileId) {
    var url = '/player.html?id=' + encodeURIComponent(fileId) +
      '&token=' + encodeURIComponent(token);
    setTimeout(function () { location.assign(url); }, 120); // 先让 toast / 状态更新渲染完
    return ok({ position_ms: 0 });
  }

  var LOCAL = {
    // ---- 内嵌播放：PWA 没有原生子窗口，一律降级为独立窗口路径 ----
    embed_status: function () { return Promise.resolve({ enabled: false, available: false }); },
    embed_sync: function () { return Promise.resolve(ok()); },
    embed_stop: function () { return Promise.resolve(ok()); },
    set_embed_player: function () { return Promise.resolve(ok()); },
    refreshEmbedState: function () { return Promise.resolve(ok()); },
    sync_native_theme: function () { return Promise.resolve(ok()); },

    // ---- 播放：跳到 PWA 播放页 ----
    play_file: function (fileId) { return Promise.resolve(gotoPlayer(fileId)); },
    play_external: function () { return unsupported('按路径播放'); },
    play_embedded: function (fileId) { return Promise.resolve(gotoPlayer(fileId)); },
    play_embedded_path: function () { return unsupported('按路径内嵌播放'); },

    // ---- 播放器状态：PWA 不在软件内轮询 PotPlayer，隐藏控制条 ----
    get_player_status: function () { return Promise.resolve({ available: false }); },
    player_control: function () { return unsupported('播放器控制'); },
    player_speed: function () { return unsupported('倍速调节（请在播放页操作）'); },
    player_fast_forward: function () { return unsupported('快进（请在播放页操作）'); },
    player_adjacent: function () { return Promise.resolve({ ok: false }); },

    // ---- 字幕：PotPlayer 外挂字幕机制不适用，P2b 走服务端烧录 ----
    find_subtitles: function () { return Promise.resolve({ ok: false, subtitles: [] }); },
    select_subtitle: function () { return unsupported('切换外挂字幕'); },
    clear_subtitle: function () { return unsupported('关闭外挂字幕'); },

    // ---- 守护 / 原生窗口：服务端在跑就报健康，避免首页误导 ----
    daemon_running: function () { return Promise.resolve({ running: true }); },
    ensure_daemon_auto_start: function () { return Promise.resolve(ok()); },
    start_daemon: function () { return unsupported('启停本机守护'); },
    stop_daemon: function () { return unsupported('启停本机守护'); },
    open_panel: function () { return unsupported('独立工具窗口（请用左侧导航）'); },
    close_panel: function () { return Promise.resolve(ok()); },
    list_panels: function () { return Promise.resolve({ ok: true, open: [] }); },

    // ---- 系统浏览器：PWA 下用新标签页打开 ----
    open_url: function (url) {
      try { window.open(String(url), '_blank', 'noopener,noreferrer'); return Promise.resolve(ok()); }
      catch (e) { return Promise.resolve({ ok: false, error: String(e) }); }
    },

    // ---- 主题：本地即时生效 + 持久化到 SQLite ----
    set_theme: function (next) {
      document.documentElement.setAttribute('data-theme', next);
      sessionStorage.setItem('mv_theme', next);
      return bridge('set_theme', [next]);
    },

    // ---- 文件对话框 / Shell 打开：PWA 无本机文件系统权限 ----
    choose_image_file: function () { return unsupported('选择本地图片'); },
    choose_directory: function () { return unsupported('选择本地目录'); },
    choose_import_file: function () { return unsupported('选择导入文件'); },
    import_alias_file: function () { return unsupported('导入词典文件'); },
    open_watched_folder: function () { return unsupported('打开本地文件夹'); },
    open_export_folder: function () { return unsupported('打开导出目录'); },
    open_data_folder: function () { return unsupported('打开数据目录'); },
    open_snapshot_notes: function () { return unsupported('打开笔记目录'); },
    obsidian_open_folder: function () { return unsupported('打开 Obsidian 目录'); },
    everything_open: function () { return unsupported('打开 Everything'); },
    open_bluetooth_settings: function () { return unsupported('蓝牙设置'); },
  };

  function bridge(name, args) {
    if (!token) {
      return Promise.resolve({ ok: false, error: '缺少访问口令，请用带 token 的地址重新打开' });
    }
    return fetch('/api/bridge', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Magic-Token': token },
      body: JSON.stringify({ name: name, args: args || [] })
    }).then(function (r) {
      return r.json().catch(function () { return { ok: false, error: 'HTTP ' + r.status }; })
        .then(function (j) {
          if (!r.ok) throw new Error(j.error || ('HTTP ' + r.status));
          if (!j.ok) throw new Error(j.error || '调用失败');
          return j.result;
        });
    });
  }

  var api = {};
  Object.keys(LOCAL).forEach(function (k) { api[k] = LOCAL[k]; });
  // 其余方法统一代理到 bridge（服务端还有一道白名单校验，双保险）。
  var dynamic = new Proxy(api, {
    get: function (target, prop) {
      if (prop in target) return target[prop];
      if (typeof prop !== 'string') return undefined;
      return function () { return bridge(prop, Array.prototype.slice.call(arguments)); };
    }
  });
  window.pywebview = { api: dynamic };

  // app.js 监听 pywebviewready；这里 api 已同步建好，app.js:3941 会立即 init()。
  // 仍然派发一次以兼容只在事件里初始化的版本（init 有 inited 幂等守卫，重复无害）。
  window.dispatchEvent(new Event('pywebviewready'));
})();
