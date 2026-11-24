/*!
 * Magic Video · iPhone PWA 桥接层
 *
 * 桌面端 app.js 只认 window.pywebview.api（见 app.js:125-132 的 call()）。
 * 这个文件在浏览器 / PWA 下伪造同名对象，把调用转发到 HTTP /api/bridge，
 * 并对「原生专属」能力做本地降级——从而让 3941 行 app.js 主体零改动复用。
 *
 * 必须在 app.js 之前同步加载（index.html 中用普通 <script>，无 defer/async）：
 * app.js:3941 在 apiReady() 为真时立即 init()，所以这里要同步把 api 建好。
 *
 * token 存储：iOS「添加到主屏幕」从主屏图标冷启动会丢掉 URL 的 ?token=，
 * 且 sessionStorage 在新会话里是空的——所以必须持久化到 localStorage，
 * 并在缺失/失效时弹出登录框让用户重新输入（见 showTokenGate）。
 */
(function () {
  'use strict';
  // 只在远程 PWA 服务注入的环境里激活；桌面 pywebview / 本地 file:// 一律不接管。
  // 由 remote_server 在返回 index.html 时注入 <meta name="magic-pwa" content="1">。
  if (document.querySelector('meta[name="magic-pwa"]') === null) return;
  if (window.pywebview && window.pywebview.api && !window.__MAGIC_PWA_SERVED__) return;

  var TOKEN_KEY = 'mv_token';
  var qs = new URLSearchParams(location.search);
  // 优先级：URL > localStorage（跨冷启动持久）> sessionStorage（旧版本兼容）
  var token = qs.get('token') || localStorage.getItem(TOKEN_KEY) || sessionStorage.getItem(TOKEN_KEY) || '';
  if (qs.get('token')) {
    localStorage.setItem(TOKEN_KEY, token);
    sessionStorage.setItem(TOKEN_KEY, token);
    // 去掉地址栏里的 token，避免截图/分享泄露；reload 后由上面的 localStorage 恢复。
    try {
      var clean = location.pathname + (qs.get('theme') ? '?theme=' + encodeURIComponent(qs.get('theme')) : '');
      history.replaceState(null, '', clean);
    } catch (e) { /* 某些 WebView 禁用 replaceState，忽略即可 */ }
  }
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

  // 缺失 / 失效的口令：弹出登录框，输入正确后写入 localStorage 并刷新。
  // 关键：不要静默 resolve({ok:false})——app.js 读路径不检查 .ok，会把它当数据
  // 读出 undefined，再由 num(v||0) 把首页统计全部归零（用户报的「数据全是 0」）。
  function showTokenGate(message) {
    if (document.getElementById('mvTokenGate')) {
      var hint = document.getElementById('mvTokenErr');
      if (hint) hint.textContent = message || '';
      return;
    }
    var wrap = document.createElement('div');
    wrap.id = 'mvTokenGate';
    wrap.setAttribute('style', 'position:fixed;inset:0;z-index:99999;display:flex;align-items:center;' +
      'justify-content:center;padding:24px;background:rgba(12,14,20,.97);color:#e8eaf0;' +
      'font-family:-apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif');
    wrap.innerHTML =
      '<div style="width:100%;max-width:360px">' +
      '<div style="font-size:22px;font-weight:700;margin-bottom:6px">Magic Video</div>' +
      '<div style="font-size:13px;line-height:1.65;color:#9aa3b5;margin-bottom:20px">' +
      '从主屏幕打开时，网址里的访问口令不会保留。请输入一次，之后会自动记住。' +
      '</div>' +
      '<input id="mvTokenInput" type="password" autocomplete="off" placeholder="访问口令" ' +
      'style="width:100%;box-sizing:border-box;padding:13px 14px;border-radius:10px;border:1px solid #3a4150;' +
      'background:#1e222b;color:#fff;font-size:16px;outline:none">' +
      '<button id="mvTokenGo" style="width:100%;margin-top:12px;padding:13px;border:0;border-radius:10px;' +
      'background:#7b9cff;color:#10131a;font-size:15px;font-weight:600">连接</button>' +
      '<div id="mvTokenErr" style="min-height:20px;margin-top:10px;color:#ff8a8a;font-size:12px">' +
      (message || '') + '</div>' +
      '</div>';
    (document.body || document.documentElement).appendChild(wrap);
    var input = document.getElementById('mvTokenInput');
    function submit() {
      var val = (input.value || '').trim();
      if (!val) { document.getElementById('mvTokenErr').textContent = '请输入访问口令'; return; }
      var btn = document.getElementById('mvTokenGo');
      btn.disabled = true; btn.textContent = '正在连接…';
      fetch('/api/bridge', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-Magic-Token': val },
        body: JSON.stringify({ name: 'get_stats', args: [] })
      }).then(function (r) {
        if (r.status === 401) throw new Error('口令不正确，请重试');
        if (!r.ok) throw new Error('服务返回 HTTP ' + r.status);
        return r.json();
      }).then(function (j) {
        if (!j.ok) throw new Error(j.error || '连接失败');
        localStorage.setItem(TOKEN_KEY, val);
        sessionStorage.setItem(TOKEN_KEY, val);
        location.reload();
      }).catch(function (e) {
        btn.disabled = false; btn.textContent = '连接';
        document.getElementById('mvTokenErr').textContent = e.message || '连接失败';
      });
    }
    document.getElementById('mvTokenGo').addEventListener('click', submit);
    input.addEventListener('keydown', function (e) { if (e.key === 'Enter') submit(); });
    setTimeout(function () { try { input.focus(); } catch (e) {} }, 60);
  }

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
    // 远程服务本身就在电脑上跑，手机端不能也不该启停它（停了自己就断连）。
    start_remote: function () { return unsupported('启停远程服务（请在电脑端「后台进程」页操作）'); },
    stop_remote: function () { return unsupported('启停远程服务（请在电脑端「后台进程」页操作）'); },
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

  // 任何失败一律 reject —— 这样调用方（init / refresh）的 try-catch 能接管，
  // 不会再出现「错误对象被当数据读 → 统计全 0」的静默故障。
  function bridge(name, args) {
    if (!token) {
      showTokenGate();
      return Promise.reject(new Error('缺少访问口令，请输入后重试'));
    }
    return fetch('/api/bridge', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Magic-Token': token },
      body: JSON.stringify({ name: name, args: args || [] })
    }).then(function (r) {
      if (r.status === 401) {
        // 口令被服务端改动 / 清库：清掉本地缓存，弹窗让用户重输。
        localStorage.removeItem(TOKEN_KEY);
        sessionStorage.removeItem(TOKEN_KEY);
        token = '';
        showTokenGate('口令已失效，请重新输入');
        throw new Error('口令已失效');
      }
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

  // 缺 token 时直接弹登录框（不用等第一次 call 触发，首屏就给明确入口）。
  if (!token) showTokenGate();

  // 离线缓存：注册 Service Worker（HTTPS 或 localhost 才可用，iOS 主屏同样有效）。
  // 失败不影响在线播放，静默降级。
  if ('serviceWorker' in navigator) {
    window.addEventListener('load', function () {
      navigator.serviceWorker.register('/sw.js').catch(function () {});
    });
  }

  // app.js 监听 pywebviewready；这里 api 已同步建好，app.js:3941 会立即 init()。
  // 仍然派发一次以兼容只在事件里初始化的版本（init 有 inited 幂等守卫，重复无害）。
  window.dispatchEvent(new Event('pywebviewready'));
})();
