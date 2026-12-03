'use strict';

// 独立工具窗口模式：index.html?panel=settings|scan|import 时，这个 WebView 只承载
// 一个视图（设置 / 扫描目录 / 导入列表）。它是原生独立窗口，能拖出主窗口边界、
// 与主窗口并行操作；主窗口里的同名入口改为开这个窗口，不再 setContent 整页替换。
const _urlParams = new URLSearchParams(location.search);
const panelMode = String(_urlParams.get('panel') || '').trim().toLowerCase();
const PANEL_VIEWS = ['settings', 'scan', 'import'];
let currentView = panelMode && PANEL_VIEWS.includes(panelMode) ? panelMode : 'home';
let lastPreviewRows = [];
let inited = false;
let searchTimer = null;
let currentTheme = document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
let embeddedMode = true;            // 软件内播放开关（设置存 SQLite）；失败自动降级外部播放
let playerStageActive = false;      // 播放舞台是否已展开
let currentPlaying = { fileId: null, path: null, title: '' };  // 上一集/下一集据此定位
let embedSyncTimer = null;          // 仅内嵌播放期间存在，退出立即清掉
let embedResizeTimer = null;
let daemonAutoStart = true;         // 设置里是否允许自动开启后台记录
let daemonBootUntil = 0;            // 启动宽限期截止时间戳：刚 Popen 时先显示「启动中」，别误报未启动

// 展示风格：黑 / 白两套。存在 SQLite 设置表里（WebView2 用 private_mode，localStorage 不持久）。
function applyTheme(theme) {
  currentTheme = theme === 'dark' ? 'dark' : 'light';
  document.documentElement.setAttribute('data-theme', currentTheme);
  const icon = document.getElementById('themeIcon');
  const label = document.getElementById('themeLabel');
  if (icon) icon.textContent = currentTheme === 'dark' ? '☀' : '☾';
  if (label) label.textContent = currentTheme === 'dark' ? '浅色' : '深色';
}

// 海报墙每行卡片数：0=自动铺满（CSS auto-fill），2~10=固定 N 列。
// 用根元素的 CSS 变量一次性作用到所有共享 .poster-grid 的视图
// （剧集墙 / 媒体库封面墙 / 看过的列表 / 网页搜索），不必逐处重绘。
let posterColumns = 0;
function applyPosterColumns(value) {
  const n = Number(value);
  posterColumns = (n >= 2 && n <= 10) ? Math.round(n) : 0;
  const root = document.documentElement.style;
  if (posterColumns) {
    root.setProperty('--poster-cols', String(posterColumns));
    root.setProperty('--poster-min', '0px');  // 固定列时 N 列等宽均分，封面最大且窄窗口不溢出
  } else {
    root.removeProperty('--poster-cols');  // 回退 auto-fill + 150px 下限
    root.removeProperty('--poster-min');
  }
}

// 封面 data URI 进程内缓存：同一作品名只向 Python 要一次。
// 后端也有按文件 mtime 失效的缓存，这里是第二层——切视图时不必把
// 几百张 base64 重新跨进程搬一遍，这是媒体库/剧集墙切换卡顿的主要来源。
const coverUriCache = new Map();

// 看过的列表：一次载入全量后本地即时过滤，行内改名只局部刷新表格
let watchedRows = [];
let watchedKeyword = '';
let watchedEditing = 0;
let watchedEditField = 'title';     // 'title'（改名）| 'season_no'（双击第几季）
let watchedGrouped = false;         // 表格视图默认平铺，不按作品折叠
let watchedViewMode = 'table';      // 看过的列表：默认平铺表格，卡片墙仍可一键切换
let watchedCovers = {};             // 作品名 -> 封面本地 URL（只读缓存，不触发抓取任务）
let watchedMetas = {};              // 'watched::<作品名>' -> { rating, tags }（作品级标注）
let watchedFolders = {};            // watched_list.id -> 匹配到的本地目录（只用来决定按钮显隐）
// 二次进入先画上次数据，再后台校验；数据指纹没变就不整表重绘。
let watchedCache = { data: null, folders: null, fp: '', foldersFp: '', at: 0 };
function watchedFingerprint(rows) {
  return JSON.stringify((rows || []).map(r => [r.id, r.title, r.title_cn, r.season_no,
    r.episode_from, r.episode_to, r.match_by, r.status, r.note, r.imported_at]));
}
function watchedTitles(rows) {
  return [...new Set((rows || []).flatMap(r => [r.title, r.title_cn])
    .map(v => String(v || '').trim()).filter(Boolean))];
}

// 看过的列表没有媒体库分组 id，评分 key 用作品名加前缀，避免和剧集墙的
// `series::*` 分组 key 撞车（同一部作品若本地有文件，两处评分各自独立）。
function watchedMetaKey(key) { return `watched::${String(key == null ? '' : key)}`; }

// 评分 / 标签角标：剧集墙与看过的列表共用同一套展示，避免两处样式漂移。
function metaTagsHtml(meta) {
  const stars = meta && meta.rating
    ? `<span class="poster-tag" title="我的评分">★ ${num(meta.rating)}</span>` : '';
  const tags = String((meta && meta.tags) || '').split(',').filter(Boolean).slice(0, 3)
    .map(t => `<span class="poster-tag">${esc(t)}</span>`).join('');
  return stars + tags;
}
const watchedOpen = new Set();     // 已展开的分组 key

const VIEW_META = {
  home: ['总览', '你的播放进度一目了然'],
  continue: ['继续观看', '从上次中断的位置接着看'],
  history: ['历史记录', '每次观看的时间与进度'],
  library: ['媒体库', '扫描到的本地视频文件'],
  stats: ['观影报告', '有效观看时长、完成率与观看日历'],
  posters: ['剧集墙', '按作品展示封面、季数与续播'],
  quicksearch: ['全盘快搜', '整台电脑的视频文件，一搜即播'],
  websearch: ['网页搜索', '同时搜 AGE动漫 与 Seeduck，结果标明来源'],
  watched: ['看过的列表', '你导入的已观看作品'],
  watchlist: ['追剧列表', '已下载 / 未下载清单，可调整顺序并对应本地剧集'],
  import: ['导入列表', '把看过的动漫一次性记录到数据库'],
  scan: ['扫描目录', '添加已下载视频的存放位置'],
  processes: ['后台进程', '启停后台记录、查看剧集图片缓存进度'],
  settings: ['设置', '播放器、记录与中文名匹配'],
};

const MATCH_LABEL = {
  builtin: ['离线词典', 'green'],
  local: ['本地词典', 'green'],
  online: ['在线匹配', 'green'],
  native: ['中文原名', 'blue'],
  user: ['手动指定', 'green'],
  base: ['主标题匹配', 'blue'],
  none: ['未匹配', 'amber'],
};

function esc(value) {
  return String(value == null ? '' : value)
    .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
}

function fmtMs(ms) {
  const s = Math.max(0, Math.floor(Number(ms || 0) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}`;
  return `${m}:${String(sec).padStart(2, '0')}`;
}

function shortDate(text) {
  return text ? String(text).slice(5, 16) : '—';
}

function num(v) { return Number(v || 0); }

function apiReady() { return !!(window.pywebview && window.pywebview.api); }

async function call(name, ...args) {
  if (!apiReady()) throw new Error('本地服务尚未就绪');
  const fn = window.pywebview.api[name];
  if (typeof fn !== 'function') throw new Error(`未实现的方法：${name}`);
  return await fn(...args);
}

function toast(message, ok) {
  const el = document.getElementById('toast');
  el.textContent = (ok === false ? '×  ' : '✓  ') + message;
  el.classList.add('show');
  clearTimeout(el._timer);
  el._timer = setTimeout(() => el.classList.remove('show'), 3200);
}

// 播放前蓝牙音箱保障：消费后端返回的 bluetooth 结果。
// disabled/active/error 静默；switched 轻提示；link_down 显示带「打开蓝牙设置」按钮的提示条。
function handleBluetoothTip(bt) {
  if (!bt || !bt.status) return;
  const s = bt.status;
  if (s === 'disabled' || s === 'active' || s === 'error') return;
  if (s === 'switched') { toast(bt.message || '已切回蓝牙音箱'); return; }
  const box = document.getElementById('btAlert');
  if (!box) return;
  const msg = document.getElementById('btAlertMsg');
  if (msg) msg.textContent = bt.message || '蓝牙音箱可能已断开';
  box.style.display = 'block';
  clearTimeout(box._timer);
  // link_down / not_found 给按钮；提示条不自动消失（避免用户来不及点），交给「知道了」关闭。
}

function dismissBluetoothAlert() {
  const box = document.getElementById('btAlert');
  if (box) box.style.display = 'none';
}

async function openBluetoothSettings() {
  try {
    const r = await call('open_bluetooth_settings');
    if (!r.ok) toast(r.error || '打开蓝牙设置失败', false);
    dismissBluetoothAlert();
  } catch (e) { toast('打开蓝牙设置失败', false); }
}

function setContent(html) { document.getElementById('content').innerHTML = html; }

// 同步取出已经缓存的封面 URL：二次进入页面时可直接画带封面的卡片，
// 不必先画占位再整墙重绘一次。
function coverUriMap(titles) {
  const out = {};
  for (const t of new Set((titles || []).map(t => String(t == null ? '' : t)))) {
    if (coverUriCache.has(t)) out[t] = coverUriCache.get(t);
  }
  return out;
}

// 局部补图：只替换占位节点 / 改 img.src，不再为每个批次整墙 innerHTML 重建。
// 400px 缩略图已由后端物化，这里只做轻量 DOM patch，保持点击后的滚动与输入流畅。
function patchCardCovers(root, map) {
  if (!root || !map) return;
  for (const card of root.querySelectorAll('.poster-card[data-title]')) {
    const url = map[card.dataset.title];
    if (!url) continue;
    let img = card.querySelector('img[data-cover-title]');
    if (img) {
      if (img.getAttribute('src') !== url) img.setAttribute('src', url);
      continue;
    }
    const ph = card.querySelector('.poster-placeholder');
    if (!ph) continue;
    const next = document.createElement('img');
    next.className = 'poster-art';
    next.dataset.coverTitle = card.dataset.title;
    next.alt = card.dataset.title;
    next.loading = 'lazy';
    next.src = url;
    ph.replaceWith(next);
  }
}

// 批量取封面本地 URL：只请求缓存里没有的标题，返回 {title: url}。
// 人工设定 / 恢复自动封面后调用 invalidateCoverCache() 让旧图不再命中。
async function coverUris(titles, onBatch) {
  // 标题必须原样作为缓存 / 返回 key：调用方（剧集墙卡片 data-title、媒体库卡片标题、
  // 看过列表 key）都用原始标题查 map。若这里 trim，末尾带空格的标题（如真实存在的
  // 「外出 … CHS 」）trim 后 key 与调用方对不上，封面明明存好了却显示占位图。
  // trim 只用来判断「是否纯空白」，不改变 key 本身。
  const list = [...new Set((titles || []).map(t => String(t == null ? '' : t)).filter(t => t.trim()))];
  const need = list.filter(t => !coverUriCache.has(t));
  // 分批取：即使只是短 URL，首次生成 300+ 张缩略图也要避免一次长任务。
  // 每批 40 张、批间让出主线程，卡片能逐批补图；已缓存标题直接秒回。
  const BATCH = 40;
  for (let i = 0; i < need.length; i += BATCH) {
    const slice = need.slice(i, i + BATCH);
    try {
      const got = await call('cover_data_uris', slice);
      Object.entries(got || {}).forEach(([k, v]) => coverUriCache.set(k, v));
    } catch (e) { /* 降级为占位图 */ }
    if (typeof onBatch === 'function') {
      const partial = {};
      list.forEach(t => { if (coverUriCache.has(t)) partial[t] = coverUriCache.get(t); });
      onBatch(partial);
    }
    // 让出渲染线程：给浏览器机会处理输入事件与已到位的卡片，避免整页无响应
    await new Promise(r => setTimeout(r, 0));
  }
  return coverUriMap(list);
}

// 冷启动空闲预热：后端已把缩略图落到磁盘，但前端 coverUriCache 是进程内态，
// 首次点媒体库才取 171 张 data URI 会等 5s+（用户实测空白卡片）。首页就绪后
// 用同一个 coverUris helper 分批补齐，用户再点媒体库/剧集墙直接命中缓存。
let coverWarmStarted = false;
async function warmCoverCache() {
  if (coverWarmStarted) return;
  coverWarmStarted = true;
  try {
    const data = await call('get_poster_wall', { keyword: '', source: 'all', match_state: '' });
    const titles = Object.keys((data && data.covers) || {});
    if (titles.length) await coverUris(titles);
  } catch (e) { /* 预热失败不影响任何页面：各页面仍会按需补图 */ }
}

// 精确失效一张封面缓存；不传 title 时全部清空（兼容旧调用）。
// 设定 / 清除单张封面后只删这一张，其它封面的 data URI 全部保留，避免整墙重传。
function invalidateCoverCache(title) {
  if (title) {
    const key = String(title == null ? '' : title);
    coverUriCache.delete(key);            // key 与 coverUris 一致：原样标题（含首尾空格）
    coverUriCache.delete(key.trim());     // 兼容清理历史遗留的 trim key
    return;
  }
  coverUriCache.clear();
}

function empty(text, sub) {
  return `<div class="empty"><div class="big">${esc(text)}</div><div>${esc(sub || '')}</div></div>`;
}

// 危险操作的二次确认：列出全部受影响路径，默认焦点在「取消」，Esc / 点遮罩都算取消。
// WebView2 的原生 confirm 不可靠且放不下一长串路径，所以用自己的模态框。
function confirmDialog({ title, message, note = '', items = [],
                         confirmText = '确认删除', danger = true }) {
  return new Promise(resolve => {
    const layer = document.createElement('div');
    layer.className = 'modal-layer';
    layer.innerHTML = `<div class="modal-box" role="dialog" aria-modal="true">
      <h3>${esc(title)}</h3>
      ${danger ? '<div class="modal-warning">⚠️ 此操作非常危险，可能导致不可逆的数据丢失！</div>' : ''}
      <p class="modal-msg">${esc(message)}</p>
      ${note ? `<p class="modal-note">${esc(note)}</p>` : ''}
      ${items.length ? `<div class="modal-list">${items.map(t => `<div class="mono">${esc(t)}</div>`).join('')}</div>` : ''}
      <div class="modal-actions">
        <button class="btn" data-modal="cancel">取消</button>
        <button class="btn btn-danger" data-modal="ok">${esc(confirmText)}</button>
      </div>
    </div>`;
    document.body.appendChild(layer);
    const done = (value) => {
      layer.remove();
      document.removeEventListener('keydown', onKey);
      resolve(value);
    };
    const onKey = (e) => { if (e.key === 'Escape') done(false); };
    layer.addEventListener('click', (e) => {
      const btn = e.target.closest('[data-modal]');
      if (btn) done(btn.dataset.modal === 'ok');
      else if (e.target === layer) done(false);
    });
    document.addEventListener('keydown', onKey);
    const cancel = layer.querySelector('[data-modal="cancel"]');
    if (cancel) cancel.focus();
  });
}

// 人工设定封面弹窗：支持 Ctrl+V 直接粘贴剪贴板图片、选本地文件、填图片网址。
// 三种来源统一收敛成 { srcType, data }，交给后端 set_cover 读取/下载/校验。
function coverDialog({ title }) {
  return new Promise(resolve => {
    const layer = document.createElement('div');
    layer.className = 'modal-layer';
    layer.innerHTML = `<div class="modal-box cover-modal" role="dialog" aria-modal="true">
      <h3>设定封面 · ${esc(title)}</h3>
      <p class="modal-msg">自动抓取拿错图时，直接在这里换一张。三种方式任选其一：</p>
      <div class="cover-drop" id="coverDrop">
        <div class="cover-preview" id="coverPreviewBox"><span>预览区</span></div>
        <div class="hint">按 <b>Ctrl + V</b> 粘贴截图/图片，或点下面的按钮选择文件</div>
      </div>
      <div class="btn-row">
        <button class="btn btn-sm" id="coverPickFile">选择本地图片…</button>
        <button class="btn btn-sm" id="coverClear" title="撤销人工封面，恢复自动抓取">恢复自动</button>
      </div>
      <div class="field"><label>或粘贴图片网址（http/https）</label>
        <input class="input" id="coverUrl" placeholder="https://example.com/poster.jpg" autocomplete="off"></div>
      <p class="hint" id="coverStatus">未选择图片</p>
      <div class="modal-actions">
        <button class="btn" data-modal="cancel">取消</button>
        <button class="btn btn-primary" data-modal="ok" id="coverOk" disabled>保存封面</button>
      </div>
    </div>`;
    document.body.appendChild(layer);
    let chosen = null;      // { srcType, data }
    const statusEl = layer.querySelector('#coverStatus');
    const okBtn = layer.querySelector('#coverOk');
    const preview = layer.querySelector('#coverPreviewBox');

    const setChosen = (srcType, data, note, previewSrc) => {
      chosen = { srcType, data };
      okBtn.disabled = false;
      statusEl.textContent = note;
      preview.innerHTML = `<img src="${esc(previewSrc || data)}" alt="封面预览">`;
    };
    const done = (value) => {
      layer.remove();
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('paste', onPaste);
      resolve(value);
    };
    const onKey = (e) => { if (e.key === 'Escape') done(null); };
    const onPaste = (e) => {
      const items = (e.clipboardData && e.clipboardData.items) || [];
      for (const item of items) {
        if (item.type && item.type.startsWith('image/')) {
          const file = item.getAsFile();
          if (!file) continue;
          const reader = new FileReader();
          reader.onload = () => setChosen('datauri', reader.result,
            `已粘贴图片（${Math.round(file.size / 1024)} KB）`, reader.result);
          reader.readAsDataURL(file);
          e.preventDefault();
          return;
        }
      }
      const text = ((e.clipboardData && e.clipboardData.getData('text')) || '').trim();
      if (/^https?:\/\//i.test(text)) {
        const input = layer.querySelector('#coverUrl');
        input.value = text;
        setChosen('url', text, '已粘贴图片网址', text);
        e.preventDefault();
      }
    };
    layer.addEventListener('click', async (e) => {
      const btn = e.target.closest('[data-modal]');
      if (btn) { done(btn.dataset.modal === 'ok' ? chosen : null); return; }
      if (e.target === layer) { done(null); return; }
      if (e.target.closest('#coverPickFile')) {
        const r = await call('choose_image_file').catch(() => ({ ok: false }));
        if (r.ok && r.path) {
          statusEl.textContent = `已选择本地文件：${r.path}`;
          chosen = { srcType: 'path', data: r.path };
          okBtn.disabled = false;
          preview.innerHTML = '<span>本地文件（保存后显示）</span>';
        } else if (r.error && r.error !== '已取消') toast(r.error, false);
      }
      if (e.target.closest('#coverClear')) {
        const r = await call('clear_cover', title).catch(() => ({ ok: false }));
        if (r.ok) { invalidateCoverCache(title); toast('已恢复自动封面，可重新抓取'); done({ clear: true }); }
        else toast(r.error || '撤销失败', false);
      }
    });
    layer.addEventListener('input', (e) => {
      if (e.target.id !== 'coverUrl') return;
      const v = e.target.value.trim();
      if (/^https?:\/\//i.test(v)) setChosen('url', v, '将按这个地址下载图片', v);
      else { chosen = null; okBtn.disabled = true; statusEl.textContent = '未选择图片'; }
    });
    document.addEventListener('keydown', onKey);
    document.addEventListener('paste', onPaste);
    layer.querySelector('#coverDrop').focus?.();
  });
}

// 轻量输入弹窗：WebView2 的原生 prompt 不可用，复用自己的模态层。
function promptDialog({ title, message, value = '', confirmText = '保存' }) {
  return new Promise(resolve => {
    const layer = document.createElement('div');
    layer.className = 'modal-layer';
    layer.innerHTML = `<div class="modal-box" role="dialog" aria-modal="true">
      <h3>${esc(title)}</h3>
      <p class="modal-msg">${esc(message)}</p>
      <input class="input" id="modalInput" value="${esc(value)}" autocomplete="off">
      <div class="modal-actions">
        <button class="btn" data-modal="cancel">取消</button>
        <button class="btn btn-primary" data-modal="ok">${esc(confirmText)}</button>
      </div>
    </div>`;
    document.body.appendChild(layer);
    const done = (ok) => {
      const text = layer.querySelector('#modalInput').value;
      layer.remove();
      document.removeEventListener('keydown', onKey);
      resolve(ok ? text.trim() : null);
    };
    const onKey = (e) => {
      if (e.key === 'Escape') done(false);
      if (e.key === 'Enter' && e.target.id === 'modalInput') done(true);
    };
    layer.addEventListener('click', (e) => {
      const btn = e.target.closest('[data-modal]');
      if (btn) done(btn.dataset.modal === 'ok');
      else if (e.target === layer) done(false);
    });
    document.addEventListener('keydown', onKey);
    const input = layer.querySelector('#modalInput');
    if (input) { input.focus(); input.select(); }
  });
}

function fmtSize(bytes) {
  const n = Number(bytes || 0);
  if (n >= 1024 * 1024 * 1024) return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${Math.round(n / 1024)} KB`;
}

// 删除本地文件的统一流程：先向后端取权威清单 → 二次确认 → 才真正移入回收站。
async function confirmAndDeleteLocalFiles(ids, groupId) {
  const preview = await call('get_delete_candidates', ids, groupId);
  if (!preview.ok) { toast(preview.error || '无法准备删除清单', false); return; }
  const usable = (preview.files || []).filter(f => f.deletable);
  const skipped = (preview.files || []).length - usable.length;
  if (!usable.length) { toast('没有可删除的本地文件（可能已移除或尚未看完）'); return; }
  const total = usable.reduce((sum, f) => sum + num(f.size), 0);
  const ok = await confirmDialog({
    title: groupId ? `删除「${preview.title || '这部作品'}」的本地文件` : '删除本地视频文件',
    message: `以下 ${usable.length} 个文件（合计 ${fmtSize(total)}）将被移入 Windows 回收站，可从回收站恢复。`
      + '观看进度、历史记录、看过的列表和媒体库记录会全部保留，不会自动删除。',
    note: skipped ? `另有 ${skipped} 个文件已移除或不符合条件，将自动跳过。` : '',
    items: usable.map(f => f.path),
    confirmText: `移入回收站（${usable.length} 个）`,
  });
  if (!ok) return;
  const r = await call('delete_local_files', usable.map(f => f.id), groupId);
  if (r.deleted) toast(`已移入回收站 ${r.deleted} 个文件 · 观看记录全部保留`, r.failed === 0);
  else toast((r.errors && r.errors[0]) || '没有文件被删除', false);
  if (r.failed) toast(`另有 ${r.failed} 个文件删除失败，记录已保留`, false);
  await refresh();
}

// ---------- 软件内播放舞台 ----------
// PotPlayer 是原生窗口：这里只负责给出一块「舞台」的屏幕矩形，
// 由 Python 侧用 SetParent 把播放器摆进去；失败会自动降级为独立窗口播放。
function hostRect() {
  const host = document.getElementById('playerHost');
  if (!host) return { x: 0, y: 74, w: 960, h: 540, dpr: 1 };
  const r = host.getBoundingClientRect();
  return { x: r.left, y: r.top, w: r.width, h: r.height, dpr: window.devicePixelRatio || 1 };
}

function openPlayerStage(title) {
  const stage = document.getElementById('playerStage');
  if (!stage) return;
  document.getElementById('playerStageTitle').textContent = title || '正在播放';
  document.getElementById('playerStageHint').textContent = '播放器已嵌入本窗口，进度照常自动记录';
  const holder = stage.querySelector('.player-holder');
  if (holder) holder.textContent = '正在启动 PotPlayer…';
  stage.hidden = false;
  playerStageActive = true;
}

function startEmbedSync() {
  clearInterval(embedSyncTimer);
  embedSyncTimer = setInterval(async () => {
    if (!playerStageActive) return;
    try { await call('embed_sync', hostRect()); } catch (e) { /* 窗口关闭时忽略 */ }
  }, 700);
}

async function stopEmbedded(silent) {
  if (!playerStageActive) return;
  playerStageActive = false;
  clearInterval(embedSyncTimer);
  embedSyncTimer = null;
  const stage = document.getElementById('playerStage');
  if (stage) stage.hidden = true;
  try { await call('embed_stop'); } catch (e) { /* 已退出时忽略 */ }
  if (!silent) toast('已退出内嵌，PotPlayer 在独立窗口继续播放');
}

async function refreshEmbedState() {
  try {
    const s = await call('embed_status');
    embeddedMode = !!s.enabled;
    const btn = document.getElementById('embedToggle');
    if (!btn) return;
    btn.classList.toggle('on', embeddedMode);
    document.getElementById('embedLabel').textContent = embeddedMode ? '内嵌播放' : '独立窗口';
    btn.title = embeddedMode ? '当前：软件内播放（点击改为独立窗口）'
      : (s.available ? '当前：独立窗口播放（点击改为软件内）' : '当前系统不支持窗口内嵌');
  } catch (e) { /* 后端尚未就绪时忽略 */ }
}

async function playSmart(kind, value, fromStart) {
  const byPath = kind === 'path';
  const started = { fileId: byPath ? null : Number(value), path: byPath ? String(value) : null,
    title: byPath ? String(value).split(/[\\/]/).pop() : '' };
  if (!embeddedMode) {
    const r = byPath
      ? await call('play_external', value)
      : await call('play_file', Number(value), fromStart);
    handleBluetoothTip(r.bluetooth);
    if (r.ok) { currentPlaying = started; syncPlayerBar(true); refreshSubtitles(); }
    toast(r.ok ? (r.position_ms ? `从 ${fmtMs(r.position_ms)} 继续播放` : '已开始播放')
      : (r.error || '播放失败'), r.ok);
    return;
  }
  // 先把舞台展开再发起调用：Python 侧要等 PotPlayer 窗口出现，属于异步等待，
  // 界面此时仍可交互，不会像以前那样「点了没反应」。
  openPlayerStage(byPath ? started.title : '正在载入…');
  const rect = hostRect();
  const r = byPath
    ? await call('play_embedded_path', value, rect)
    : await call('play_embedded', Number(value), fromStart, rect);
  handleBluetoothTip(r.bluetooth);
  if (!r.ok) {
    await stopEmbedded(true);
    toast(r.error || '播放失败', false);
    return;
  }
  if (!r.embedded) {
    currentPlaying = started;
    await stopEmbedded(true);
    toast(r.reason || '已自动降级为独立窗口播放', true);
    return;
  }
  currentPlaying = { ...started, title: r.title || started.title };
  syncPlayerBar(true);
  refreshSubtitles();
  const titleEl = document.getElementById('playerStageTitle');
  if (titleEl) titleEl.textContent = currentPlaying.title || '正在播放';
  const hintEl = document.getElementById('playerEpisodeHint');
  if (hintEl) hintEl.textContent = currentPlaying.title || '';
  const holder = document.querySelector('#playerStage .player-holder');
  if (holder) holder.textContent = '';
  startEmbedSync();
  toast(r.position_ms ? `从 ${fmtMs(r.position_ms)} 继续播放（软件内）` : '已在软件内开始播放');
}

// ---------- 播放控制条（保留 PotPlayer，快捷键注入 + 命令行换片） ----------
async function playerControl(action) {
  const r = await call('player_control', action);
  // 成功时不弹提示（画面本身就是反馈），失败必须说清原因：
  // 旧实现只投快捷键，键位不对或内嵌成子窗口时就静默失败，用户只看到「点了没反应」。
  if (!r.ok) {
    toast(r.error || '播放控制失败', false);
  } else {
    updatePlayerChip();
    syncPlayerBar(true);
  }
  return r;
}

async function playerAdjacent(direction) {
  if (!currentPlaying.fileId) { toast('请先从媒体库或剧集墙播放一集', false); return; }
  const r = await call('player_adjacent', currentPlaying.fileId, direction);
  if (!r.ok) { toast(r.error || '没有相邻剧集', false); return; }
  toast(`${direction === 'prev' ? '上一集' : '下一集'}：${r.title}（${r.index}/${r.total}）`);
  await playSmart('id', r.file_id, true);
}

// 一键快进 1 分 25 秒：后端读当前位置 + 绝对 seek，不受倍速/自定义键位影响。
async function playerFastForward() {
  const r = await call('player_fast_forward', 85);
  if (!r.ok) { toast(r.error || '快进失败', false); return r; }
  toast(r.at_end ? '已经到片尾了'
    : `已快进 ${fmtMs(r.delta_ms)}（当前 ${fmtMs(r.target_ms)}）`, !r.at_end);
  updatePlayerChip();
  return r;
}

async function setPlayerSpeed(value) {
  const r = await call('player_speed', Number(value));
  if (!r.ok) { toast(r.error || '倍速设置失败', false); return; }
  toast(r.exact ? `倍速已设为 ${r.actual}×`
    : `已设为 ${r.actual}×（本机步进 ${r.step}，${value}× 无法精确到达；可在「设置 → 播放控制」把步进改成 0.25）`, true);
}

function toggleStageZoom() {
  const stage = document.getElementById('playerStage');
  if (!stage) return;
  // 独立窗口播放时没有内嵌舞台：直接把全屏键投给 PotPlayer。
  // 之前这里直接 return，导致顶栏全屏按钮在独立窗口模式下点了没反应。
  if (stage.hidden) {
    if (!embeddedMode) call('player_control', 'fullscreen').catch(() => {});
    return;
  }
  // 内嵌时 PotPlayer 是子窗口，触发它自身全屏会脱离父窗口并破坏布局。
  // 因此只把播放区放大到整个窗口；独立窗口模式才把全屏键投给播放器。
  const zoomed = stage.classList.toggle('stage-zoom');
  const btn = document.getElementById('playerFullscreen');
  if (btn) btn.textContent = zoomed ? '⛶ 还原' : '⛶ 全屏';
  if (zoomed && playerStageActive) call('embed_sync', hostRect()).catch(() => {});
  if (!embeddedMode) call('player_control', 'fullscreen').catch(() => {});
}

function progressItem(r, actions) {
  const name = r.display_title || r.title_guess || r.filename || '未知文件';
  // 作品名（series 分组 label）与剧集墙同源：用户改过文件夹名 / 手改过作品名时，
  // 单集名（display_title 从文件名推导）往往还是旧的。两行都显示，一眼对上是哪部剧。
  const work = String(r.work_title || '').trim();
  const workLine = work && work !== name
    ? `<div class="work-name">${esc(work)}</div>` : '';
  const follow = !!r.after_completed;
  const ep = follow
    ? ` · 接第 ${num(r.from_episode)} 集 → 第 ${num(r.episode_no)} 集`
    : (r.episode_no ? ` · 第 ${r.episode_no} 集` : '');
  const season = r.season_no ? ` · 第 ${r.season_no} 季` : '';
  const pct = Math.min(100, Math.max(0, num(r.percent)));
  const pos = fmtMs(r.position_ms), dur = fmtMs(r.duration_ms);
  const done = num(r.completed) === 1;
  return `<div class="item">
    <div class="thumb">▶</div>
    <div class="body">
      ${workLine}
      <div class="name">${esc(name)}${esc(ep)}${esc(season)}
        ${follow ? '<span class="badge amber">下一集</span>' : (done ? '<span class="badge green">已看完</span>' : '<span class="badge blue">在看</span>')}</div>
      <div class="meta">${esc(r.filename || '')}</div>
      <div class="bar ${done ? 'done' : ''}"><span style="width:${pct}%"></span></div>
      <div class="meta">${pos} / ${dur} · ${pct.toFixed(0)}% · 最近 ${shortDate(r.last_played_at)}</div>
    </div>
    <div class="right">${actions === false ? '' : `<div class="btn-row">
      <button class="btn btn-primary btn-sm" data-action="play" data-id="${r.file_id}">${follow ? '播放下一集' : '继续观看'}</button>
      <button class="btn btn-sm" data-action="play-start" data-id="${r.file_id}">从头播放</button>
      <button class="btn btn-sm" data-action="mark-watched" data-id="${r.file_id}">标记已看</button>
      <button class="btn btn-sm" data-action="dismiss-continue" data-id="${follow && r.from_file_id ? r.from_file_id : r.file_id}"
        title="从继续观看移除（软删除：进度与观看记录全部保留，再次播放会自动回来）">移除</button>
    </div>`}</div>
  </div>`;
}

function statsBlock(s) {
  const items = [
    ['媒体库文件', s.files], ['导入的已看作品', s.watched],
    ['正在追的进度', s.in_progress], ['观看记录', s.sessions],
  ];
  return `<div class="stats">${items.map(([label, value]) =>
    `<div class="stat"><div class="label">${label}</div><div class="value">${num(value)}</div></div>`).join('')}</div>`;
}

async function renderHome() {
  const [s, cont, st] = await Promise.all([
    call('get_stats'), call('get_continue_watching', 6), call('get_player_status'),
  ]);
  const playing = st.available
    ? `<div class="card"><h3>正在播放</h3>
        <p class="hint">${esc(st.title_cn || st.media_name)} · ${fmtMs(st.position_ms)} / ${fmtMs(st.duration_ms)} · ${st.state === 'playing' ? '播放中' : st.state === 'paused' ? '已暂停' : '已停止'}
        ${st.healthy ? '<span class="badge green">进度回读正常</span>' : '<span class="badge amber">消息接口自检异常</span>'}</p>
        <div class="bar"><span style="width:${Math.min(100, num(st.percent))}%"></span></div></div>`
    : `<div class="card"><h3>正在播放</h3><p class="hint">PotPlayer 当前未运行。打开任意视频后，这里会实时显示进度，并自动写入历史。</p></div>`;

  setContent(`${statsBlock(s)}${playing}
    <div class="card"><div class="section-head"><h3>继续观看</h3>
      <button class="btn btn-sm" data-action="goto" data-view="continue">查看全部</button></div>
      <div class="list">${cont.length ? cont.map(r => progressItem(r)).join('') : empty('还没有播放记录', '在下方导入列表或扫描视频目录后即可开始')}</div>
    </div>
    <div class="card"><h3>快速开始</h3><p class="hint">三步用起来：导入看过的作品 → 添加视频目录 → 从「继续观看」点开任意一集。</p>
      <div class="btn-row">
        <button class="btn btn-primary" data-action="goto" data-view="import">导入看过的列表</button>
        <button class="btn" data-action="goto" data-view="scan">添加视频目录</button>
      </div></div>`);
}

async function renderContinue() {
  const [list, done] = await Promise.all([
    call('get_continue_watching', 100), call('get_completed', 20),
  ]);
  setContent(`<div class="card"><h3>继续观看</h3>
    <p class="hint">点击「继续观看」会用 PotPlayer 从上次的位置打开，播放过程按设置页的间隔自动记录。
      某一集看完后，这里会换成<b>下一集</b>入口（点一下直接从头播），全剧看完才会消失。
      不想再看某条可点「移除」：只是从本列表隐藏（软删除），进度、断点与观看会话全部保留，再次播放会自动回来。</p>
    <div class="list">${list.length ? list.map(r => progressItem(r)).join('') : empty('暂无进行中的播放', '先扫描目录并播放一集试试')}</div></div>
    <div class="card"><h3>已看完（可纠错 / 可清理本地文件）</h3>
    <p class="hint">标错或想重看时点「标记未看」即可恢复；观看历史不会被删除。已看完的单集可人工把本地文件移入回收站，
      <b>观看进度、历史记录与看过的列表全部保留</b>。整部剧全部看完后，「剧集墙」和「媒体库 → 剧集展示」里会出现整部清理入口。</p>
    <div class="list">${done.length ? done.map(r => {
      const single = r.display_title || r.filename;
      const work = String(r.work_title || '').trim();
      const workLine = work && work !== single
        ? `<div class="work-name">${esc(work)}</div>` : '';
      return `<div class="item">
      <div class="thumb">✓</div>
      <div class="body">${workLine}<div class="name">${esc(single)}
        ${r.episode_no ? esc(' · 第 ' + r.episode_no + ' 集') : ''}
        ${r.deleted_at ? '<span class="badge amber">本地文件已移除</span>' : ''}</div>
        <div class="meta">${esc(r.filename || '')} · 最近 ${esc(shortDate(r.last_played_at))}</div></div>
      <div class="right"><div class="btn-row" style="justify-content:flex-end">
        <button class="btn btn-primary btn-sm" data-action="mark-unwatched" data-id="${r.file_id}">标记未看</button>
        <button class="btn btn-sm" data-action="reset-progress" data-id="${r.file_id}">重置进度</button>
        ${r.deleted_at ? '' : `<button class="btn btn-sm btn-danger" data-action="delete-local-file"
          data-id="${r.file_id}" title="把这一集的本地文件移入回收站">删除本地文件</button>`}
      </div></div></div>`;}).join('') : empty('还没有已看完的条目', '进度达到设置页的阈值后会自动出现在这里')}</div></div>`);
}

async function renderHistory() {
  const list = await call('get_history', 200);
  const batchBar = list.length ? `<div class="btn-row" style="margin:0 0 12px;align-items:center">
      <label class="hint" style="display:flex;align-items:center;gap:6px;margin:0">
        <input type="checkbox" id="historySelectAll"> 全选</label>
      <button class="btn btn-sm" data-action="history-batch" data-mode="watched">批量标记已看</button>
      <button class="btn btn-sm" data-action="history-batch" data-mode="unwatched">批量标记未看</button>
      <button class="btn btn-sm" data-action="history-batch" data-mode="reset">批量重置进度</button>
      <span class="hint" id="historyBatchInfo" style="margin:0">未选择</span>
    </div>` : '';
  setContent(`<div class="card"><h3>历史记录</h3>
    <p class="hint">共 ${list.length} 部作品，每部只显示<b>最新一次</b>观看（旧会话原样保留在数据库里，只是不重复刷屏）。可人工删除单条记录；
      <b>软件不会自动删除任何观看记录</b>，删除一条会话也不会影响播放进度、本地文件或看过的列表。</p>
    ${batchBar}
    <div class="list">${list.length ? list.map(r => `<div class="item">
      <label style="display:flex;align-items:center;padding:0 6px 0 2px">
        <input type="checkbox" class="history-pick" data-file-id="${num(r.file_id)}"></label>
      <div class="thumb">⌚</div>
      <div class="body"><div class="name">${esc(r.display_title || r.filename || '未知文件')}
        ${r.episode_no ? esc(' · 第 ' + r.episode_no + ' 集') : ''}</div>
        <div class="meta">${esc(shortDate(r.started_at))} → ${esc(shortDate(r.ended_at))}
          ${r.path ? `<span class="mono" title="${esc(r.path)}"> · ${esc(r.filename || '')}</span>` : ''}</div></div>
      <div class="right">${fmtMs(r.from_ms)} → ${fmtMs(r.to_ms)}<br><span class="mono">最远 ${fmtMs(r.max_ms)}</span>
        <div class="btn-row" style="justify-content:flex-end;margin-top:6px">
          <button class="btn btn-sm btn-danger" data-action="delete-history" data-id="${num(r.id)}"
            data-name="${esc(r.display_title || r.filename || '未知文件')}">删除</button>
        </div></div>
    </div>`).join('') : empty('还没有历史记录', '播放任意视频后会自动出现在这里')}</div></div>`);
}

// 历史页批量选择：勾选变化时更新「已选 N 项」提示
function updateHistoryBatchInfo() {
  const picked = document.querySelectorAll('.history-pick:checked');
  const info = document.getElementById('historyBatchInfo');
  if (info) info.textContent = picked.length ? `已选 ${picked.length} 项` : '未选择';
}

// ---- 全量文件列表：「扫描结果」与「媒体库」共用 ---------------------------
const fileListState = {
  keyword: '', page: 1, page_size: 200,
  directory_id: 0, match_state: '', sort: 'newest',
  view_mode: 'flat', mode_touched: false,
  // 媒体库 / 扫描页共用：默认「纯查看」，改名 / 删除文件等编辑按钮收进「编辑模式」。
  // 与剧集墙的 posterState.editMode 各自独立记忆。
  editMode: false,
};

// 上一次成功载入的列表数据：切「纯查看 / 编辑模式」时从缓存重绘，
// 不重新查库、不重拉封面（封面 data URI 已在载入时转换好）。
let fileListCache = { mode: '', data: null };

// 树状视图：只缓存当前分组结果 + 已展开节点，展开/折叠不重复查库
const treeState = { data: null, open: new Set() };

// 「查看分集 / 媒体库搜索」带着关键词跳过来时记下来源视图，媒体库顶部就能返回；
// 直接点左侧导航进媒体库不记（那是正常浏览，没有「上一页」可回）。
let viewReturn = null;

function fileViewModeHandler(value) {
  const mode = ['cards', 'series', 'flat', 'folder'].includes(value) ? value : 'flat';
  if (mode !== fileListState.view_mode) treeState.open.clear();
  fileListState.view_mode = mode;
  fileListState.mode_touched = true;
}

function option(value, label, current) {
  return `<option value="${esc(value)}" ${String(value) === String(current) ? 'selected' : ''}>${esc(label)}</option>`;
}

// 从剧集墙 / 看过的列表带关键词跳进媒体库时，顶部给一个返回入口
function backRow() {
  if (currentView !== 'library' || !viewReturn) return '';
  return `<div class="btn-row back-row" style="margin:2px 0 10px">
    <button class="btn btn-sm" data-action="goto-back"
      title="回到刚才那一页，不用再重新找一遍">← 返回${esc(viewReturn.label)}</button>
    <span class="hint">当前带搜索词「${esc(fileListState.keyword)}」；返回后原页面的状态不变</span>
  </div>`;
}

function fileListCard(title, hint, directories) {
  const s = fileListState;
  const dirs = ['<option value="0">全部目录</option>']
    .concat((directories || []).map(d => option(d.id, `${d.path}（${num(d.files)}）`, s.directory_id)));
  return `<div class="card"><div class="section-head">
      <h3>${esc(title)}</h3><span class="badge blue" id="fileListCount">正在统计…</span></div>
    <p class="hint">${hint}</p>
    ${backRow()}
    <div class="file-toolbar">
      <input class="input" id="fileSearch" placeholder="搜索文件名 / 中文名 / 原名 / 路径…" value="${esc(s.keyword)}">
      <select class="input" id="fileDir">${dirs.join('')}</select>
      <select class="input" id="fileMatch">
        ${option('', '全部状态', s.match_state)}${option('matched', '已匹配中文', s.match_state)}
        ${option('unmatched', '未匹配中文', s.match_state)}${option('progress', '有播放进度', s.match_state)}
        ${option('with_cover', '有封面', s.match_state)}${option('no_cover', '没封面', s.match_state)}
      </select>
      <select class="input" id="fileSort">
        ${option('newest', '最近扫描', s.sort)}${option('name', '文件名', s.sort)}
        ${option('cn', '中文名', s.sort)}${option('size', '文件体积', s.sort)}
        ${option('progress', '观看进度', s.sort)}
      </select>
      <select class="input" id="filePageSize">
        ${option(100, '每页 100 条', s.page_size)}${option(200, '每页 200 条', s.page_size)}
        ${option(500, '每页 500 条', s.page_size)}${option(0, '一次显示全部', s.page_size)}
      </select>
    </div>
    <div class="tree-toolbar">
      <span class="tree-toolbar-label">展示方式</span>
      <select class="input" id="fileViewMode">
        ${option('cards', '封面墙（每部作品一张卡片）', s.view_mode)}
        ${option('series', '剧集展示（作品 → 季 → 集）', s.view_mode)}
        ${option('folder', '目录结构（扫描根目录 → 子目录）', s.view_mode)}
        ${option('flat', '平铺列表', s.view_mode)}
      </select>
      <span class="hint" id="treeSummary">按剧集分组，展开季即可看到每一集</span>
      <button class="btn btn-sm" data-action="tree-expand-all">展开全部分组</button>
      <button class="btn btn-sm" data-action="tree-collapse-all">全部折叠</button>
      <button class="btn btn-sm ${!s.editMode ? 'btn-primary' : ''}" data-action="file-edit-mode"
        data-edit="0" title="只浏览与播放，不显示改名 / 删除文件等按钮">纯查看</button>
      <button class="btn btn-sm ${s.editMode ? 'btn-primary' : ''}" data-action="file-edit-mode"
        data-edit="1" title="显示改名 / 删除文件 / 删除整部本地文件">编辑模式</button>
      <select class="input" id="fileCols" title="封面墙一行展示几张；数字越小海报越大">
        ${option(0, '每行：自动', posterColumns)}${option(3, '每行 3 张', posterColumns)}
        ${option(4, '每行 4 张', posterColumns)}${option(5, '每行 5 张', posterColumns)}
        ${option(6, '每行 6 张', posterColumns)}${option(7, '每行 7 张', posterColumns)}
        ${option(8, '每行 8 张', posterColumns)}${option(9, '每行 9 张', posterColumns)}
        ${option(10, '每行 10 张', posterColumns)}
      </select>
    </div>
    <div class="btn-row" style="margin-bottom:10px">
      <button class="btn btn-sm" data-action="file-refresh">刷新列表</button>
      <button class="btn btn-sm" data-action="goto" data-view="scan">管理扫描目录</button>
    </div>
    <div id="fileListPager" class="pager-row"></div>
    <div id="fileListBox" class="list">${empty('正在加载文件列表', '默认每页 200 条；切换「一次显示全部」可查看全部文件')}</div>
  </div>`;
}

function fileListRows(rows) {
  if (!rows.length) return empty('没有符合条件的文件', '换个关键词，或把筛选条件改成「全部」');
  return rows.map(r => {
    const [label, tone] = r.match_by ? (MATCH_LABEL[r.match_by] || ['—', '']) : ['未匹配', 'amber'];
    const pct = num(r.percent);
    const ep = r.episode_no ? esc(` · 第 ${r.episode_no} 集`) : '';
    return `<div class="item file-row">
      <button class="thumb thumb-btn" data-action="play" data-id="${r.id}" title="用 PotPlayer 打开">▶</button>
      <div class="body"><div class="name">
        <button class="link-btn" data-action="play" data-id="${r.id}" title="点击直接播放">${esc(r.display_title || r.filename)}</button>
        ${ep}${r.title_cn ? '<span class="badge green">已匹配中文</span>' : ''}
        <span class="badge ${tone}">${esc(label)}</span>
        ${num(r.completed) === 1 ? '<span class="badge green">已看完</span>' : ''}
        ${r.deleted_at ? '<span class="badge amber">本地文件已移除</span>' : ''}
        ${(r.versions && r.versions.length > 1)
          ? `<span class="badge">${r.versions.length} 个版本</span>
             <select class="input version-select" style="width:auto;font-size:11px;padding:2px 6px"
               title="同一集有多个文件（BD / WEB 等），选一个播放；进度各自独立">
               ${r.versions.map(v => `<option value="${v.file_id}" ${v.file_id === r.id ? 'selected' : ''}>${esc(v.filename)}</option>`).join('')}
             </select>` : ''}
      </div>
      <div class="meta">${esc(r.filename)}</div>
      <div class="mono">${esc(r.path)}</div></div>
      <div class="right">${pct ? `${pct.toFixed(0)}%<br>` : ''}
        <div class="btn-row" style="justify-content:flex-end;margin-top:6px">
          <button class="btn btn-primary btn-sm" data-action="play" data-id="${r.id}">播放</button>
          <button class="btn btn-sm" data-action="play-start" data-id="${r.id}">从头播放</button>
          ${fileListState.editMode && num(r.completed) === 1 && !r.deleted_at
            ? `<button class="btn btn-sm btn-danger" data-action="delete-local-file" data-id="${r.id}"
                title="把这一集的本地文件移入回收站，观看记录保留">删除文件</button>` : ''}
        </div></div>
    </div>`;
  }).join('');
}

function fileListPagerHtml(data) {
  if (data.page_size <= 0) {
    return `<span>已一次显示全部 <b>${num(data.total)}</b> 个文件</span>
      <button class="btn btn-sm" data-action="file-paged">回到分页</button>`;
  }
  const prev = num(data.page) > 1, next = num(data.page) < num(data.pages);
  return `<button class="btn btn-sm" data-action="file-prev" ${prev ? '' : 'disabled'}>上一页</button>
    <span>第 <b>${num(data.page)}</b> / ${num(data.pages)} 页 · 显示 ${num(data.from)}–${num(data.to)} / ${num(data.total)} 条</span>
    <button class="btn btn-sm" data-action="file-next" ${next ? '' : 'disabled'}>下一页</button>
    <input class="input pager-input" id="filePageJump" type="number" min="1" max="${num(data.pages)}" value="${num(data.page)}">
    <button class="btn btn-sm" data-action="file-jump">跳转</button>
    <button class="btn btn-sm" data-action="file-all">显示全部 ${num(data.total_all)} 个</button>`;
}

function treeNodeHtml(node, depth) {
  const open = treeState.open.has(node.id);
  const icon = node.kind === 'series' ? '▣' : node.kind === 'season' ? '▤' : '▱';
  const badges = `${num(node.watched_count) ? `<span class="badge green">已看 ${num(node.watched_count)}</span>` : ''}
    ${num(node.playing_count) ? `<span class="badge amber">在看 ${num(node.playing_count)}</span>` : ''}`;
  const play = node.next_file_id
    ? `<button class="btn btn-sm" data-action="play" data-id="${num(node.next_file_id)}">${num(node.playing_count) ? '继续观看' : '播放下一集'}</button>`
    : '';
  // 整部剧全部看完后才出现人工清理入口；已移除的文件不算，避免重复点
  const cleanup = fileListState.editMode && node.kind === 'series' && node.all_done && num(node.removable_count) > 0
    ? `<button class="btn btn-sm btn-danger" data-action="delete-series-files"
        data-node="${esc(node.id)}" title="把这部作品的全部本地文件移入回收站，观看记录保留">删除整部本地文件</button>`
    : '';
  // 用户可编辑作品/分组名称：只改展示标签，不碰磁盘文件与播放记录
  const rename = fileListState.editMode && node.kind === 'series'
    ? `<button class="btn btn-sm" data-action="rename-work" data-node="${esc(node.id)}"
        data-name="${esc(node.label)}" title="修改这部作品在软件里显示的名称">改名</button>`
    : '';
  const children = open
    ? `<div class="tree-children">
        ${node.children.map(c => treeNodeHtml(c, depth + 1)).join('')}
        ${node.files.length ? `<div class="tree-leaf">${fileListRows(node.files)}</div>` : ''}
      </div>` : '';
  return `<div class="tree-node tree-node-${esc(node.kind)}" data-depth="${num(depth)}">
    <div class="tree-head">
      <button class="tree-caret" data-action="tree-toggle" data-node="${esc(node.id)}"
        title="展开 / 折叠">${open ? '▾' : '▸'}</button>
      <span class="tree-icon">${icon}</span>
      <span class="tree-label">${esc(node.label)}</span>
      <span class="tree-sub">${esc(node.sub || '')}</span>
      ${badges}
      ${node.kind === 'series' && node.all_done && num(node.removable_count) === 0
        ? '<span class="badge amber">本地文件已移除</span>' : ''}
      <span class="tree-actions">${rename}${play}${cleanup}</span>
    </div>${children}</div>`;
}

function treeHtml(data) {
  if (!data.groups || !data.groups.length) {
    return empty('没有符合条件的文件', '换个关键词，或把筛选条件改成「全部」');
  }
  return `<div class="tree-root">${data.groups.map(g => treeNodeHtml(g, 0)).join('')}</div>`;
}

function treePagerHtml(data) {
  const label = fileListState.view_mode === 'folder'
    ? '目录结构（扫描根目录 → 子目录）' : '剧集展示（作品 → 季 → 集）';
  return `<span>${esc(label)} · 当前筛选 <b>${num(data.total)}</b> 个文件 ·
      <b>${num(data.group_count)}</b> 个分组（不受每页条数限制，节点按需展开）</span>
    <button class="btn btn-sm" data-action="file-flat">切回平铺列表</button>`;
}

// 搜索时自动把命中的分组展开；结果很多时只展开第一层，避免一次渲染上千行
function autoExpandHits(data) {
  if (!fileListState.keyword) return;
  const full = num(data.total) <= 120;
  const walk = (node, depth) => {
    if (depth === 0 || full) treeState.open.add(node.id);
    if (full) node.children.forEach(c => walk(c, depth + 1));
  };
  data.groups.forEach(g => walk(g, 0));
}

function renderTree() {
  const box = document.getElementById('fileListBox');
  if (box && treeState.data) box.innerHTML = treeHtml(treeState.data);
}

async function loadFileList() {
  const box = document.getElementById('fileListBox');
  if (!box) return;
  const mode = fileListState.view_mode;
  let data;
  try {
    const api = mode === 'flat' ? 'get_media_files_page'
      : mode === 'cards' ? 'get_poster_wall' : 'get_media_tree';
    data = await call(api, { ...fileListState, mode });
  } catch (err) {
    box.innerHTML = empty('列表加载失败', String(err && err.message || err));
    return;
  }
  const count = document.getElementById('fileListCount');
  const pager = document.getElementById('fileListPager');
  const summary = document.getElementById('treeSummary');
  if (mode === 'cards') {
    treeState.data = null;
    const covers = data.covers || {};
    const titles = Object.keys(covers);
    // 封面 data URI 的 await 放到 paint 占位之后：旧代码在 paint 之前就 await
    // coverUris，首屏仍要等全部封面转换完才有画面，两段式渲染形同虚设。
    if (count) count.textContent = `${num(data.total)} 部作品 · 已有封面 ${titles.length} 张`;
    if (pager) pager.innerHTML = `<span>封面墙 · <b>${num(data.shown || data.total)}</b> 部作品（一次最多 300 张卡片）</span>
      <button class="btn btn-sm" data-action="file-flat">切回平铺列表</button>`;
    if (summary) summary.textContent = '每部作品一张封面卡片，只显示一个作品名；点「查看分集」带搜索词进入剧集展示';
    const cards = data.cards || [];
    // 两段式渲染：已有封面直接画进首帧；缺的只做局部 patch，不再整墙 innerHTML 重建。
    const cached = coverUriMap(titles);
    const allCached = titles.length > 0 && Object.keys(cached).length === titles.length;
    const paint = (coverMap) => {
      box.innerHTML = cards.length
        ? `<div class="poster-grid">${cards.map(c => posterCardHtml(c, (coverMap || {})[c.title], fileListState.editMode)).join('')}</div>`
        : empty('还没有作品卡片', '先扫描目录；封面可在「后台进程」页抓取');
    };
    paint(cached);
    if (titles.length && !allCached) {
      // data.covers 存回本地 URL：repaintFileList / 单卡刷新共用这份缓存
      data.covers = await coverUris(titles, partial => patchCardCovers(box, partial));
      patchCardCovers(box, data.covers);
    } else {
      data.covers = cached;
    }
    fileListCache = { mode, data };
    return;
  }
  if (count) count.textContent =
    `库内 ${num(data.total_all)} 个文件 · 已匹配中文 ${num(data.matched)} · 当前筛选 ${num(data.total)} 个`;
  if (mode === 'flat') {
    treeState.data = null;
    if (pager) pager.innerHTML = fileListPagerHtml(data);
    if (summary) summary.textContent = '当前是平铺列表，可切换成封面墙 / 剧集展示 / 目录结构';
    box.innerHTML = fileListRows(data.rows || []);
    fileListCache = { mode, data };
  } else {
    treeState.data = data;
    if (pager) pager.innerHTML = treePagerHtml(data);
    if (summary) summary.textContent = mode === 'folder'
      ? '按扫描根目录 → 子目录 → 文件展开，目录名即磁盘上的真实文件夹'
      : '同一部作品归为一组；有季标记的按第 1 季 / 第 2 季展开，无季标记的直接挂在作品下';
    autoExpandHits(data);
    box.innerHTML = treeHtml(data);
    fileListCache = { mode, data };
  }
}

// 切「纯查看 / 编辑模式」只重绘、不重新查库：数据与封面 data URI 都已在缓存里。
// 缓存不可用（例如刚进页面还没载入完）时返回 false，由调用方退回 loadFileList()。
function repaintFileList() {
  const box = document.getElementById('fileListBox');
  const c = fileListCache;
  if (!box || !c.data || c.mode !== fileListState.view_mode) return false;
  if (c.mode === 'cards') {
    const cards = c.data.cards || [];
    const covers = c.data.covers || {};
    box.innerHTML = cards.length
      ? `<div class="poster-grid">${cards.map(x => posterCardHtml(x, covers[x.title], fileListState.editMode)).join('')}</div>`
      : empty('还没有作品卡片', '先扫描目录；封面可在「后台进程」页抓取');
  } else if (c.mode === 'flat') {
    box.innerHTML = fileListRows(c.data.rows || []);
  } else {
    treeState.data = c.data;
    box.innerHTML = treeHtml(c.data);
  }
  return true;
}

function syncFileEditModeButtons() {
  document.querySelectorAll('[data-action="file-edit-mode"]').forEach(b => {
    b.classList.toggle('btn-primary', (b.dataset.edit === '1') === fileListState.editMode);
  });
}

// 目录列表变动不频繁：短 TTL 复用，避免每次切媒体库 / 扫描页都等一次查询
let dirsCache = { at: 0, rows: [] };
async function getDirectoriesCached() {
  if (dirsCache.rows.length && Date.now() - dirsCache.at < 8000) return dirsCache.rows;
  const dirs = await call('get_directories');
  dirsCache = { at: Date.now(), rows: dirs || [] };
  return dirsCache.rows;
}

async function renderLibrary() {
  if (!fileListState.mode_touched) fileListState.view_mode = 'cards';
  // 先给即时反馈：点导航立刻出画面，不等「查目录 + 全库分组 + 封面转换」三步串行返回
  setContent(`<div class="card">${empty('正在打开媒体库…', '读取作品分组与封面缓存')}</div>`);
  const dirs = await getDirectoriesCached();
  setContent(fileListCard(
    '媒体库 · 按作品浏览',
    '默认是「封面墙」：每部作品一张封面卡片、只显示一个作品名；可随时切换成剧集展示（作品 → 季 → 集）、目录结构或平铺列表。搜索、筛选与点击播放四种视图都可用。默认<b>纯查看</b>，切到<b>编辑模式</b>才出现改名 / 删除文件 / 删除整部本地文件。',
    dirs,
  ));
  await loadFileList();
  const input = document.getElementById('fileSearch');
  if (input) input.focus();
}

// 双击进入编辑后，Enter / 点保存 / 光标移开三条路径共用同一套保存逻辑
let watchedSaving = false;
async function saveWatchedEdit(rid) {
  if (watchedSaving) return;
  const isSeason = watchedEditField === 'season_no';
  // 「第几季」走专用 API，只改 season_no，不动作品名/中文名/原文/集数
  const seasonEl = isSeason ? document.getElementById('watchedEditSeason') : null;
  const titleEl = document.getElementById('watchedEditTitle');
  const cnEl = document.getElementById('watchedEditCn');
  if (isSeason ? !seasonEl : (!titleEl || !cnEl)) return;
  watchedSaving = true;
  try {
    const r = isSeason
      ? await call('set_watched_season', Number(rid), seasonEl.value)
      : await call('update_watched', Number(rid), titleEl.value, cnEl.value);
    if (!r.ok) { toast(r.error || '保存失败', false); return; }  // 保留编辑态供重试
    const i = watchedRows.findIndex(x => Number(x.id) === Number(rid));
    if (i >= 0) watchedRows[i] = r.row;
    watchedEditing = 0;
    renderWatchedRows();
    toast(isSeason ? '季数已更新' : (r.learned ? '名称已更新，中文名已记住' : '名称已更新'));
  } finally { watchedSaving = false; }
}

// 只有匹配到扫描目录的作品才显示「打开文件夹」；按钮只带条目 id，路径由后端现算现校验
function watchedFolderButton(rowId) {
  return watchedFolders[Number(rowId)]
    ? `<button class="btn btn-sm" data-action="open-watched-folder" data-id="${num(rowId)}"
        title="在文件资源管理器里打开这个作品所在的文件夹">打开文件夹</button>`
    : '';
}

function watchedRowHtml(r) {
  const [label, tone] = MATCH_LABEL[r.match_by] || ['—', ''];
  if (watchedEditing === Number(r.id)) {
    const actions = `<div class="watched-actions">
        <button class="btn btn-primary btn-sm" data-action="save-watched" data-id="${r.id}">保存</button>
        <button class="btn btn-sm" data-action="cancel-watched">取消</button>
      </div>`;
    if (watchedEditField === 'season_no') {
      // 季数单独一个入口：只显示一个数字框，其他列保持只读，避免误改作品名
      return `<tr class="watched-edit">
        <td>${esc(r.title)}<input type="hidden" id="watchedEditCn" value="${esc(r.title_cn || '')}"></td>
        <td><span class="badge ${tone}">${esc(label)}</span></td>
        <td><input class="input" id="watchedEditSeason" type="number" min="1" max="999"
          value="${r.season_no ? num(r.season_no) : ''}" placeholder="留空=清空" autocomplete="off"></td>
        <td colspan="2" class="hint">只改这一条的季数；留空表示未标注季，导入原文与集数不变。</td>
        <td>${actions}</td>
      </tr>`;
    }
    // 中文名列不再展示，但已匹配/手改过的中文名要原样保留：用隐藏域带回给后端。
    return `<tr class="watched-edit">
      <td><input class="input" id="watchedEditTitle" value="${esc(r.title)}" autocomplete="off">
        <input type="hidden" id="watchedEditCn" value="${esc(r.title_cn || '')}"></td>
      <td colspan="4" class="hint">改名只影响这一条；导入原文与已记住的中文名保持不变。</td>
      <td>${actions}</td>
    </tr>`;
  }
  return `<tr>
    <td data-edit-watched="${r.id}" data-field="title" title="双击编辑">${esc(r.title)}${r.status === 'pending_review' ? ' <span class="badge amber" title="导入时未匹配到中文名，可双击左侧作品名补上">待确认</span>' : ''}</td>
    <td><span class="badge ${tone}">${esc(label)}</span></td>
    <td data-edit-watched="${r.id}" data-field="season_no" title="双击修改第几季">${r.season_no ? esc(r.season_no) : '—'}</td>
    <td>${r.episode_from ? esc(`${r.episode_from}–${r.episode_to || r.episode_from}`) : '—'}</td>
    <td>${esc(shortDate(r.imported_at))}</td>
    <td><div class="watched-actions">
      ${watchedFolderButton(r.id)}
      <button class="btn btn-sm" data-action="edit-watched" data-id="${r.id}">改名</button>
      <button class="btn btn-sm" data-action="rate-work"
        data-node="${esc(watchedMetaKey(watchedRowKey(r)))}" data-name="${esc(watchedRowKey(r))}"
        data-rating="${num((watchedMetas[watchedMetaKey(watchedRowKey(r))] || {}).rating)}"
        data-tags="${esc((watchedMetas[watchedMetaKey(watchedRowKey(r))] || {}).tags || '')}"
        title="给这部作品打分、加标签（纯本地保存）">评分</button>
      <button class="btn btn-sm" data-action="set-cover" data-name="${esc(watchedRowKey(r))}"
        title="自动抓错图时，粘贴/选择/填网址手动设定这张封面">设定封面</button>
      <button class="btn btn-sm btn-danger" data-action="delete-watched" data-id="${r.id}">删除</button>
    </div></td>
  </tr>`;
}

// 看过的列表里「一部作品」的标识：卡片墙分组与表格行的评分 key 必须用同一个，
// 否则同一条记录在两种视图里会显示成两个不同的评分。
function watchedRowKey(r) {
  return String((r && (r.title || r.title_cn)) || '').trim() || '(未命名)';
}

// 卡片墙按「作品名」折叠：一部作品一张卡片，只展示一个名字，不补中文名列
function groupWatchedRows(rows) {
  const map = new Map();
  rows.forEach(r => {
    const key = watchedRowKey(r);
    if (!map.has(key)) map.set(key, { key, label: key, title: r.title,
      cn: String(r.title_cn || '').trim(), seasons: new Set(), rows: [] });
    const g = map.get(key);
    g.rows.push(r);
    if (r.season_no) g.seasons.add(Number(r.season_no));
  });
  return [...map.values()];
}

// 卡片墙：每部作品一张封面卡片，只显示一个作品名；封面纯读缓存，不触发抓取。
// 结构与剧集墙保持一致：外层是普通块（可滚动），真正排版的 grid 在内层，
// 避免「grid + 作为 flex 子项」两套布局互相拉扯导致卡片挤成一团。
function watchedCardsHtml(groups) {
  const cards = groups.map(g => {
    const cover = watchedCovers[g.key] || watchedCovers[g.title] || watchedCovers[g.cn] || '';
    const art = cover
      ? `<img class="poster-art" data-cover-title="${esc(g.key)}" src="${cover}" alt="${esc(g.key)}" loading="lazy">`
      : `<div class="poster-art poster-placeholder"><span>${esc((g.key || '?').slice(0, 2))}</span></div>`;
    const seasons = g.seasons.size ? `<span class="poster-tag">${g.seasons.size} 季</span>` : '';
    // 一张卡可能对应多季/多条，取组内第一条能匹配到本地目录的记录
    const folderRow = g.rows.find(r => watchedFolders[Number(r.id)]) || g.rows[0];
    const metaKey = watchedMetaKey(g.key);
    const meta = watchedMetas[metaKey] || {};
    // 用户要求：除了「查看分集」，剧集墙卡片上的编辑按钮这里都要有。
    // 「查看分集」不放进来看过的列表——它可能根本没有本地文件，跳过去只会是空列表。
    return `<div class="poster-card" data-title="${esc(g.key)}">${art}
      <div class="poster-body">
        <div class="poster-title" title="${esc(g.key)}">${esc(g.key)}</div>
        <div class="poster-meta">${g.rows.length} 条记录</div>
        <div class="poster-tags">${seasons}${metaTagsHtml(meta)}</div>
        <div class="poster-actions">
          ${folderRow ? watchedFolderButton(folderRow.id) : ''}
          <button class="btn btn-sm" data-action="rename-watched-group"
            data-key="${esc(g.key)}" data-ids="${esc(g.rows.map(r => num(r.id)).join(','))}"
            title="修改这部作品在软件里显示的名称；同一作品的各季记录一起改">改名</button>
          <button class="btn btn-sm" data-action="rate-work" data-node="${esc(metaKey)}"
            data-name="${esc(g.key)}" data-rating="${num(meta.rating)}"
            data-tags="${esc(meta.tags || '')}" title="给这部作品打分、加标签（纯本地保存）">评分</button>
          <button class="btn btn-sm" data-action="set-cover" data-name="${esc(g.key)}"
            title="自动抓错图时，粘贴/选择/填网址手动设定这张封面">设定封面</button>
          <button class="btn btn-sm" data-action="watched-view-mode">查看条目</button>
        </div>
      </div></div>`;
  }).join('');
  return cards ? `<div class="poster-grid">${cards}</div>` : '';
}

// 只重写列表容器：搜索框不重建，输入焦点与光标始终保留
function renderWatchedRows() {
  const box = document.getElementById('watchedListBody');
  const cardBox = document.getElementById('watchedCards');
  if (!box || !cardBox) return;
  const kw = watchedKeyword.trim().toLowerCase();
  const rows = kw ? watchedRows.filter(r =>
    [r.title, r.title_cn, r.raw_text, r.note].some(v =>
      String(v == null ? '' : v).toLowerCase().includes(kw))) : watchedRows;
  const count = document.getElementById('watchedCount');
  const groups = groupWatchedRows(rows);
  // 卡片墙走整页滚动（和剧集墙一致），表格才需要「吃满高度 + 表头固定」。
  // 之前卡片模式也套 content-fill，grid 既当 flex 子项又被 overflow 裁剪，
  // 卡片被压成一条还丢掉标题——这里是那次的修正。
  const content = document.getElementById('content');
  if (content) content.classList.toggle('content-fill', watchedViewMode !== 'cards');
  if (count) count.textContent = (kw ? `匹配 ${rows.length} / 共 ${watchedRows.length} 条`
    : `共 ${watchedRows.length} 条`) + (watchedViewMode === 'cards' || watchedGrouped
      ? ` · ${groups.length} 部作品` : '');
  if (watchedViewMode === 'cards') {
    box.innerHTML = '';
    cardBox.innerHTML = rows.length
      ? watchedCardsHtml(groups)
      : empty(kw ? '没有匹配的作品' : '还没有导入',
        kw ? '换个关键词，或点「清空搜索」' : '到「导入列表」粘贴你的动漫清单');
    return;
  }
  cardBox.innerHTML = '';
  if (!rows.length) {
    box.innerHTML = `<tr><td colspan="6">${empty(kw ? '没有匹配的作品' : '还没有导入',
      kw ? '换个关键词，或点「清空搜索」' : '到「导入列表」粘贴你的动漫清单')}</td></tr>`;
    return;
  }
  if (!watchedGrouped) { box.innerHTML = rows.map(watchedRowHtml).join(''); return; }
  // 搜索时自动展开命中的分组，结果多时也不至于一屏全是组头
  const autoOpen = !!kw && groups.length <= 12;
  box.innerHTML = groups.map(g => {
    const open = autoOpen || watchedOpen.has(g.key) || g.rows.length === 1;
    const seasons = [...g.seasons].sort((a, b) => a - b);
    const summary = seasons.length ? `${seasons.length} 季（S${seasons.join(' / S')}）` : '未标注季';
    const head = `<tr class="watched-group-row"><td colspan="6">
      <button class="watched-group-toggle" data-action="watched-group-toggle" data-key="${esc(g.key)}">
        <span class="tree-caret">${open ? '▾' : '▸'}</span>
        <b>${esc(g.label)}</b><span class="watched-group-meta">${g.rows.length} 条 · ${esc(summary)}</span>
      </button></td></tr>`;
    return head + (open ? g.rows.map(watchedRowHtml).join('') : '');
  }).join('');
}

async function renderWatched() {
  const cards = watchedViewMode === 'cards';
  // 先出页面骨架，再并行取数据：同步 / 封面 / 作品标注都不得挡住列表首屏。
  setContent(`<div class="card watched-card"><div class="section-head"><h3>看过的列表</h3>
      <span class="badge blue" id="watchedCount">正在统计…</span></div>
    <p class="hint">你手动导入的已观看作品。<b>默认平铺表格</b>：一行一条、不按作品折叠，
      <b>双击作品名改名、双击「季」这一格改第几季</b>（留空表示未标注季），改完失焦或回车即保存；
      切到卡片墙后每部作品一张封面卡片、只显示一个作品名，导入原文始终保留。
      <b>能在扫描目录里匹配到对应作品时</b>，条目上会出现「打开文件夹」，用资源管理器跳到该文件所在目录。</p>
    <div class="watched-toolbar">
      <input class="input" id="watchedSearch" placeholder="搜索作品名 / 中文名 / 导入原文 / 备注…" value="${esc(watchedKeyword)}" autocomplete="off">
      <button class="btn btn-sm" data-action="watched-view-mode">${cards ? '切换为表格' : '切换为卡片墙'}</button>
      ${cards ? '' : `<button class="btn btn-sm" data-action="watched-group-mode">${watchedGrouped ? '切换为平铺' : '按作品分组'}</button>`}
      <button class="btn btn-sm" data-action="sync-watched-history" title="把播放记录里已看完的作品回补到本列表">从播放记录同步</button>
      <button class="btn btn-sm" data-action="clean-watched" title="修正旧版导入残留的脏标题与「- 完」垃圾行">清洗脏数据</button>
      <button class="btn btn-sm" data-action="watched-clear-search">清空搜索</button>
    </div>
    <div id="watchedCards" class="watched-cards" ${cards ? '' : 'hidden'}></div>
    <div class="table-wrap" ${cards ? 'hidden' : ''}><table><thead><tr><th>作品名</th><th>匹配方式</th><th>季</th><th>集数范围</th><th>导入时间</th><th></th></tr></thead>
    <tbody id="watchedListBody"></tbody></table></div></div>`);
  const input = document.getElementById('watchedSearch');
  if (input) { input.focus(); input.setSelectionRange(input.value.length, input.value.length); }

  // 二次进入：先用上次数据同步上屏，IPC 校验放后台；数据没变就不重绘整张表。
  const cached = !watchedKeyword && watchedCache.data ? watchedCache : null;
  if (cached) {
    watchedRows = cached.data;
    watchedFolders = cached.folders || {};
    watchedEditing = 0;
    watchedEditField = 'title';
    watchedCovers = coverUriMap(watchedTitles(watchedRows));
    watchedMetas = {};
    renderWatchedRows();
  }

  const dataPromise = (async () => {
    // 静默兜底同步：节流在后端 8 秒；失败或慢都不阻塞列表。
    const syncPromise = call('sync_watched_auto').catch(() => null);
    // 列表数据与「匹配到的本地目录」并行取；目录接口异常时只隐藏按钮，不影响列表本身
    const [rows, folderData] = await Promise.all([
      call('get_watched_list', 0),
      call('watched_folders').catch(() => ({ folders: {} })),
    ]);
    const folders = (folderData && folderData.folders) || {};
    const fp = watchedFingerprint(rows);
    const foldersFp = JSON.stringify(folders);
    const changed = !cached || fp !== watchedCache.fp || foldersFp !== watchedCache.foldersFp;
    watchedRows = rows;
    watchedFolders = folders;
    if (changed) {
      watchedCache = { data: rows, folders, fp, foldersFp, at: Date.now() };
      watchedEditing = 0;
      watchedEditField = 'title';
      watchedCovers = coverUriMap(watchedTitles(rows));
      watchedMetas = {};
      renderWatchedRows();
    }
    const autoSynced = await syncPromise;
    if (autoSynced && autoSynced.added) {
      toast(`已自动同步 ${autoSynced.added} 部作品到看过的列表`);
      try {
        const fresh = await call('get_watched_list', 0);
        const freshFp = watchedFingerprint(fresh);
        if (freshFp !== watchedCache.fp) {
          watchedRows = fresh;
          watchedCache = { ...watchedCache, data: fresh, fp: freshFp, at: Date.now() };
          renderWatchedRows();
        }
      } catch (_) { /* 首屏数据已可用，刷新失败不影响使用 */ }
    }
    return rows;
  })();
  if (!cached) await dataPromise;

  void (async () => {
    const rows = await dataPromise;
    const metaKeys = groupWatchedRows(rows).map(g => watchedMetaKey(g.key));
    if (!metaKeys.length) return;
    try {
      const metaRes = await call('get_work_meta', metaKeys);
      watchedMetas = (metaRes && metaRes.items) || {};
      renderWatchedRows();
    } catch (_) { /* 降级：不显示星标 */ }
  })();

  // 封面只在卡片墙需要；表格模式完全不请求，避免 1400+ 标题拖慢打开速度。
  if (!cards) return;
  void (async () => {
    const rows = await dataPromise;
    const titles = watchedTitles(rows);
    if (!titles.length) return;
    void coverUris(titles, partial => {
      watchedCovers = { ...watchedCovers, ...partial };
      patchCardCovers(document.getElementById('watchedCards'), partial);
    }).then(map => {
      watchedCovers = map;
      patchCardCovers(document.getElementById('watchedCards'), map);
    });
  })();
}

async function renderImport() {
  const dict = await call('dictionary_status');
  setContent(`<div class="card"><h3>导入看过的动漫列表</h3>
    <p class="hint">每行一个作品，支持 <b>作品名</b>、<b>作品名 S2 01-12</b>、<b>作品名 第1季 1-25集</b>，
    也支持 CSV「作品名,季,起始集,结束集」。以 # 开头的行会被忽略。</p>
    <div class="notice">点「解析预览」时就会自动匹配中文名：先查随程序自带的离线词典（${num(dict.builtin_terms)} 部作品）与本地已学对照（${num(dict.learned)} 条），
    未命中的外文名再尝试在线检索。结果当场写入数据库，没有定时任务；预览里的中文名可以直接改，改动会被记住。</div>
    <div class="field"><textarea class="input" id="importText" placeholder="进击的巨人&#10;更衣人偶坠入爱河 S2 01-12&#10;葬送的芙莉莲,1,1,28&#10;Sono Bisque Doll wa Koi wo Suru&#10;Attack on Titan 第1季 1-25"></textarea></div>
    <div class="btn-row" style="margin-bottom:16px">
      <button class="btn btn-primary" data-action="preview">解析预览并匹配中文名</button>
      <button class="btn" data-action="commit">确认导入</button>
      <button class="btn" data-action="goto" data-view="watched">查看已导入</button>
    </div>
    <div id="previewBox">${empty('等待输入', '粘贴清单后点击「解析预览并匹配中文名」')}</div></div>
  <div class="card" style="margin-top:14px"><h3>导入清单文件（MAL / Bangumi）</h3>
    <p class="hint">支持 MyAnimeList 导出的 <span class="mono">animelist.xml</span> 与 Bangumi Takeout 的
      <span class="mono">.json</span>（数组或「每行一个对象」都行）。解析后先给<b>差异报告</b>：
      只本地有 / 只清单有 / 进度不同 / 中文名冲突 / 本地已有文件但没记录，确认后才写库。</p>
    <div class="field"><label>清单文件路径</label>
      <div style="display:flex;gap:9px">
        <input class="input" id="listImportPath" placeholder="例如 D:\\Downloads\\animelist.xml">
        <button class="btn" data-action="choose-import-file">浏览</button>
      </div></div>
    <div class="btn-row">
      <button class="btn btn-primary" data-action="preview-list">解析清单并对比</button>
      <button class="btn" data-action="commit-list">按差异报告合并</button>
    </div>
    <div class="hint">合并规则：进度<b>只增不减</b>（清单里的旧进度一律忽略，绝不降级）·
      中文名只补空，手改的名字永不被覆盖 · 不会删除任何已有记录。</div>
  </div>`);
}

function renderPreview(data) {
  lastPreviewRows = data.rows || [];
  const m = data.match || {};
  const onlineNote = m.online_available
    ? '在线检索已启用（连通性在本次导入时实测）'
    : '在线检索已降级为离线词典；可在设置里配置代理后点「重新匹配」';
  const groupCount = (data.groups || []).length;
  document.getElementById('previewBox').innerHTML = `<div class="notice">
    解析出 <b>${num(groupCount || data.total)}</b> 部作品 / ${data.total} 条记录（多季作品会拆成「作品 + 季」）·
    重复 ${data.duplicates} 条（导入时自动跳过）·
    自动匹配 ${num(m.matched)} 条（离线词典 ${num(m.by_builtin)} / 在线 ${num(m.by_online)}）·
    未匹配 ${data.unmatched_cn} 条<br><span class="hint">${esc(onlineNote)}；中文名列可直接编辑，改动会记入词典。
    已自动忽略「（完）」「剧场版说明」「括号集数」等标记。</span></div>
    <div class="table-wrap"><table><thead><tr><th>作品名</th><th>中文名（可编辑）</th><th>季</th><th>集数</th><th>匹配状态</th></tr></thead><tbody>
    ${lastPreviewRows.length ? lastPreviewRows.map((r, i) => {
      const [label, tone] = r.duplicate ? ['已存在', 'amber'] : (MATCH_LABEL[r.match_by] || ['—', '']);
      return `<tr>
      <td>${esc(r.title)}</td>
      <td><input class="input cn-edit" data-idx="${i}" value="${esc(r.title_cn)}"
        style="padding:6px 9px;font-size:12px;min-width:180px"></td>
      <td>${r.season_no || '—'}</td>
      <td>${r.episode_from ? esc(`${r.episode_from}–${r.episode_to}`) : '—'}</td>
      <td><span class="badge ${tone}">${esc(label)}</span></td>
    </tr>`;
    }).join('') : `<tr><td colspan="5">没有解析出有效条目</td></tr>`}</tbody></table></div>${pendingBlock(data)}${diffBlock(data.diff)}`;
}

function diffBlock(d) {
  if (!d || !d.summary) return '';
  const s = d.summary;
  const table = (head, rows) => `<div class="table-wrap"><table><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table></div>`;
  return `<div class="card" style="margin-top:14px"><h3>差异报告</h3>
    <div class="notice">本地 <b>${num(s.local)}</b> 部 · 清单 <b>${num(s.incoming)}</b> 部 ·
      只清单有 <b>${num(s.only_imported)}</b> · 只本地有 <b>${num(s.only_local)}</b> ·
      进度不同 <b>${num(s.progress_gap)}</b> · 中文名冲突 <b>${num(s.title_conflict)}</b> ·
      本地已有文件 <b>${num(s.file_ready)}</b><br>
      <span class="hint">「只清单有」会在合并时新增；「只本地有」不动；「进度不同」按只增不减处理。</span></div>
    ${s.progress_gap ? `<p class="hint">进度差异（合并时只增不减）：</p>
      ${table('<th>作品</th><th>本地看到</th><th>清单记录</th><th>合并处理</th>',
        d.progress_gap.slice(0, 30).map(g => `<tr>
          <td>${esc(g.title)}</td><td>${g.local_to || '—'}</td><td>${g.incoming_to || '—'}</td>
          <td>${g.direction === 'import_ahead' ? '补到清单进度' : '保持本地（不降级）'}</td></tr>`).join(''))}` : ''}
    ${s.title_conflict ? `<p class="hint">中文名冲突（保留本地，手改优先）：</p>
      ${table('<th>原名</th><th>本地中文名</th><th>清单中文名</th>',
        d.title_conflict.slice(0, 30).map(c => `<tr>
          <td>${esc(c.title)}</td><td>${esc(c.local_cn)}${c.user_edited ? ' <span class="badge amber">手改</span>' : ''}</td>
          <td>${esc(c.incoming_cn)}</td></tr>`).join(''))}` : ''}
    ${s.file_ready ? `<p class="hint">清单里有、本地还没记录，但<b>本地确实有文件</b>
      （文件命中 + 标题校验双判定通过）：</p>
      ${table('<th>作品</th><th>命中文件数</th><th>关键词</th>',
        d.file_ready.slice(0, 30).map(f => `<tr>
          <td>${esc(f.title)}</td><td>${num(f.files)}</td>
          <td class="mono">${esc(f.keyword)}</td></tr>`).join(''))}` : ''}
  </div>`;
}

function pendingBlock(data) {
  const pending = (data && data.pending) || [];
  if (!pending.length) return '';
  return `<div class="card" style="margin-top:14px">
    <h3>待确认：${pending.length} 条未匹配到中文名</h3>
    <p class="hint">这些行的标题是外文原名，离线词典和在线检索都没查到。三种处理方式：
      <b>直接导入</b>（在「看过的列表」里带「待确认」徽章，随时可补名字）、
      <b>先在上方「中文名」列补上</b>再导入（改动会被记住）、
      <b>勾选「暂不导入」</b>本次跳过该条（下次还能再导入）。
      程序不会因为没匹配上就静默丢行。</p>
    <div class="table-wrap"><table><thead><tr>
      <th>暂不导入</th><th>原名</th><th>季</th><th>集数</th><th>备注</th></tr></thead><tbody>
    ${pending.map(p => `<tr>
      <td><input type="checkbox" class="skip-row" data-idx="${p.index}"></td>
      <td>${esc(p.title)}</td>
      <td>${p.season_no || '—'}</td>
      <td>${p.episode_from ? esc(`${p.episode_from}–${p.episode_to}`) : '—'}</td>
      <td>${esc(p.note || '—')}</td>
    </tr>`).join('')}</tbody></table></div></div>`;
}

function episodeReviewCard(review) {
  const rows = (review && review.rows) || [];
  if (!rows.length) {
    return `<div class="card"><h3>集数待确认</h3>
      <p class="hint" style="margin:0">没有需要确认的文件。只有 <code>[01]</code>、<code>01-02</code>
        这类<b>写义有歧义</b>的文件名才会进这里，<code>S01E02</code> / <code>第03话</code> 一律自动识别。</p></div>`;
  }
  return `<div class="card"><h3>集数待确认 <span class="badge amber">${num(rows.length)} 条</span></h3>
    <p class="hint">这些文件名的集数写法有歧义（<code>[01]</code>、<code>01-02</code> 之类），
      与其猜错不如让你确认一次。确认后会记成「手动指定」，重新扫描不会再覆盖。</p>
    <div class="list">${rows.map(r => `<div class="item">
      <div class="body"><div class="name">${esc(r.display_title || r.filename)}</div>
        <div class="meta mono" style="font-size:11px">${esc(r.filename)}</div></div>
      <div class="right"><div class="btn-row" style="justify-content:flex-end;align-items:center">
        <label class="hint" style="margin:0">季</label>
        <input class="input" style="width:56px" id="ep-se-${r.id}" value="${r.season_no ?? ''}" placeholder="-">
        <label class="hint" style="margin:0">集</label>
        <input class="input" style="width:56px" id="ep-epi-${r.id}" value="${r.episode_no ?? ''}" placeholder="-">
        <button class="btn btn-sm btn-primary" data-action="save-episode" data-id="${r.id}">确认</button>
      </div></div></div>`).join('')}</div>
  </div>`;
}

async function renderScan() {
  if (!fileListState.mode_touched) fileListState.view_mode = 'folder';
  const [dirs, dict, last, review] = await Promise.all([
    call('get_directories'), call('dictionary_status'), call('get_last_scan'),
    call('get_episode_review', 200),
  ]);
  setContent(`<div class="card"><h3>添加视频目录</h3>
    <p class="hint">添加后会自动递归扫描常见的视频格式（mkv / mp4 / avi / ts 等），跳过样片、特典与字幕文件，
    并在这次扫描里就把外文文件名匹配成中文名。</p>
    <div class="field"><label>目录绝对路径</label>
      <div style="display:flex;gap:9px"><input class="input" id="dirPath" placeholder="例如 D:\\Anime\\已下载">
        <button class="btn" data-action="choose-dir">浏览</button>
        <button class="btn btn-primary" data-action="add-dir">添加并扫描</button></div>
      <div class="tip">路径含空格也可以，直接粘贴即可。</div></div>
    ${last ? `<div class="notice">上次扫描：新增 ${num(last.added)} 个文件，更新 ${num(last.updated)} 个，
      自动匹配中文名 ${num(last.matched_cn)} / ${num(last.match_total)} 条。</div>` : ''}
    <div class="list">${dirs.length ? dirs.map(d => `<div class="item">
      <div class="thumb">▤</div><div class="body"><div class="name">${esc(d.path)}</div>
        <div class="meta">${num(d.files)} 个文件 · 最近扫描 ${esc(shortDate(d.last_scan_at))}
          ${num(d.enabled) ? '<span class="badge green">已启用</span>' : '<span class="badge">已停用</span>'}</div></div>
      <div class="right"><div class="btn-row" style="justify-content:flex-end">
        <button class="btn btn-sm" data-action="toggle-dir" data-id="${d.id}" data-enabled="${num(d.enabled)}">${num(d.enabled) ? '停用' : '启用'}</button>
        <button class="btn btn-sm btn-danger" data-action="remove-dir" data-id="${d.id}">移除</button>
      </div></div></div>`).join('') : empty('还没有添加目录', '添加一个已下载视频所在的文件夹')}</div>
    <div class="btn-row" style="margin-top:14px"><button class="btn" data-action="scan">重新扫描全部</button></div>
  </div>
  ${episodeReviewCard(review)}
  <div class="card"><h3>外文名 → 中文名</h3>
    <p class="hint">匹配只在导入列表、扫描目录或点「重新匹配」时执行，<b>没有每日定时任务、没有待补全队列</b>。
    优先命中离线词典，未命中的外文名会尝试在线检索；本机连不上时自动降级，不阻塞扫描和播放记录。</p>
    <div class="notice">词典共 <b>${num(dict.alias_total)}</b> 条对照（内置 ${num(dict.builtin)} 条 / 已学 ${num(dict.learned)} 条）·
      尚未匹配 <b>${num(dict.unmatched)}</b> 条 ·
      在线检索${dict.online_available ? '<span class="badge green">已启用</span>' : '<span class="badge amber">已降级</span>'}
      ${dict.online_error ? `<br><span class="mono" style="font-size:11px">${esc(dict.online_error)}</span>` : ''}</div>
    <div class="btn-row">
      <button class="btn btn-primary" data-action="rematch">重新匹配未识别标题</button>
      <button class="btn" data-action="rematch-force" title="清空刮削缓存后重新联网匹配，手改过的中文名不会被覆盖">强制重新刮削</button>
      <button class="btn" data-action="import-alias-file">导入手动补充词典</button>
      <button class="btn" data-action="open-data">打开数据目录</button>
    </div></div>
  ${fileListCard('扫描结果 · 全部文件',
    '本次及历次扫描到的视频都会列在这里。默认按磁盘上的<b>目录结构</b>展示（扫描根目录 → 子目录 → 文件），可搜索、按目录或匹配状态筛选；也能切换成封面墙 / 剧集展示 / 平铺列表。点文件名即可调用 PotPlayer 播放。',
    dirs)}`);
  await loadFileList();
}

function switchHtml(key, on, label, desc) {
  return `<div class="switch-row"><div><div>${esc(label)}</div><div class="desc">${esc(desc)}</div></div>
    <button class="switch ${on ? 'on' : ''}" data-setting="${key}" data-value="${on ? 1 : 0}"></button></div>`;
}

function isOn(v) { return v === true || v === 1 || v === '1' || v === 'true' || v === 'on'; }

// ---------- 设置弹窗（IDEA 式：左侧分类 + 右侧内容）----------
// 所有分类面板一次性渲染、只切可见性：保存时仍按 #set-xxx / [data-setting] 一次收全量字段，
// 不会因为「没切到那个分类」而漏存——这是把长设置页拆成多页时最容易踩的坑。
const SETTINGS_TABS = [
  ['player', '播放与记录'],
  ['keys', '播放控制键位'],
  ['match', '中文名与刮削'],
  ['search', '全盘快搜'],
  ['blacklist', '视频黑名单'],
  ['obsidian', 'Obsidian 笔记'],
  ['library', '媒体库体检'],
  ['backup', '备份与导出'],
  ['about', '数据与外观'],
];

let settingsTab = SETTINGS_TABS[0][0];

function switchSettingsTab(id) {
  if (!SETTINGS_TABS.some(([k]) => k === id)) id = SETTINGS_TABS[0][0];
  settingsTab = id;
  const nav = document.getElementById('settingsNav');
  if (nav) {
    nav.querySelectorAll('.settings-nav-item')
      .forEach(b => b.classList.toggle('active', b.dataset.tab === id));
  }
  const pane = document.getElementById('settingsPane');
  if (pane) {
    pane.querySelectorAll('.pane').forEach(p => p.classList.toggle('active', p.dataset.pane === id));
  }
}

function closeSettingsDialog() {
  const root = document.getElementById('settingsModal');
  if (root) root.hidden = true;
}

// ---- 独立工具窗口（panel 模式）---------------------------------------------
// panel 窗口的界面：顶部一条工具条（标题 + 关闭），内容区只渲染它的那一个视图。
// 侧栏、顶栏播放控制、播放舞台、设置浮层容器在 panel 模式下全部隐藏（见 style.css）。
function closePanelWindow() {
  if (!panelMode) return;
  call('close_panel', panelMode).catch(() => {});
  // 无 IPC 时用浏览器兜底：pywebview 的 window.close() 会被 closing 钩子拦成隐藏
  try { window.close(); } catch (e) { /* 忽略 */ }
}

function setupPanelChrome() {
  if (!panelMode) return;
  document.body.classList.add('panel-mode');
  document.title = (VIEW_META[panelMode] || [panelMode])[0];
  // 顶栏标题同步成当前面板名（顶栏本身会被 CSS 隐藏，但 document.title 给原生标题栏兜底）
  const vt = document.getElementById('viewTitle');
  const vs = document.getElementById('viewSubtitle');
  const meta = VIEW_META[panelMode] || [panelMode, ''];
  if (vt) vt.textContent = meta[0];
  if (vs) vs.textContent = meta[1] || '';
  // 内容区前插一条轻量工具条：只有关闭按钮，原生标题栏负责拖动 / 最小化 / 缩放。
  const content = document.getElementById('content');
  if (content) {
    const bar = document.createElement('div');
    bar.className = 'panel-toolbar';
    bar.innerHTML = `<span class="panel-toolbar-title">${esc(meta[0])}</span>
      <button class="btn btn-sm" data-action="close-panel" title="关闭此窗口（Esc）">关闭 ✕</button>`;
    content.parentNode.insertBefore(bar, content);
  }
}

async function openSettingsDialog() {
  const root = document.getElementById('settingsModal');
  if (!root) return;
  const nav = document.getElementById('settingsNav');
  const pane = document.getElementById('settingsPane');
  if (nav) nav.innerHTML = '<div class="settings-loading">读取中…</div>';
  if (pane) pane.innerHTML = '<div class="settings-loading">正在读取设置…</div>';
  root.hidden = false;
  try {
    await renderSettings();
  } catch (err) {
    if (pane) pane.innerHTML = `<div class="card">${empty('设置读取失败', String(err && err.message || err))}</div>`;
  }
}

async function renderSettings() {
  const s = await call('get_settings');
  const d = s.dictionary || {};
  const o = s.obsidian || {};
  const nav = document.getElementById('settingsNav');
  const pane = document.getElementById('settingsPane');
  if (!nav || !pane) return;
  nav.innerHTML = SETTINGS_TABS.map(([id, label]) =>
    `<button class="settings-nav-item" data-action="settings-tab" data-tab="${id}">${label}</button>`).join('');
  pane.innerHTML = `
    <section class="pane" data-pane="player">
    <div class="card"><h3>播放器与记录</h3>
      <div class="field"><label>PotPlayer 可执行文件路径</label>
        <input class="input" id="set-potplayer_path" value="${esc(s.potplayer_path)}">
        <div class="tip">${s.potplayer_exists ? '已找到该文件' : '⚠ 文件不存在，请修正路径'}</div></div>
      <div class="field"><label>蓝牙音箱名称（可选）</label>
        <input class="input" id="set-bluetooth_speaker_name" value="${esc(s.bluetooth_speaker_name || '')}" placeholder="例如 Aura Studio 5">
        <div class="tip">填系统里显示的音箱名（写一部分即可，不区分大小写），留空表示不启用。<b>点播放时</b>：音箱已连上但被切到别的输出 → 自动切回它；音箱真的断开了 → 弹提示并给「打开蓝牙设置」按钮。蓝牙链路断联时 Windows 无法由软件可靠自动重连，需手动连一次。</div></div>
      ${switchHtml('embed_player', isOn(s.embed_player), '在软件内播放 PotPlayer',
        '播放器窗口直接嵌入本软件；嵌入失败会自动切回独立窗口，播放和历史记录都不中断')}
      <div class="field"><label>播放状态轮询间隔（秒）</label>
        <input class="input" type="number" min="1" max="30" id="set-poll_interval_sec" value="${esc(s.poll_interval_sec)}"></div>
      <div class="field"><label>自动标记「已看完」的进度阈值（%）</label>
        <input class="input" type="number" min="50" max="100" id="set-complete_percent" value="${esc(s.complete_percent)}"></div>
      <div class="field"><label>片头忽略（秒）</label>
        <input class="input" type="number" min="0" max="600" id="set-ignore_seconds_at_start" value="${esc(s.ignore_seconds_at_start ?? 30)}">
        <div class="tip">看不够这么久不留续播点，避免「点开几秒就被记成在看」</div></div>
      <div class="field"><label>最低续播进度（%）</label>
        <input class="input" type="number" min="0" max="50" id="set-min_resume_percent" value="${esc(s.min_resume_percent ?? 5)}"></div>
      <div class="field"><label>片尾忽略（%）</label>
        <input class="input" type="number" min="0" max="30" id="set-ignore_percent_at_end" value="${esc(s.ignore_percent_at_end ?? 8)}">
        <div class="tip">剩余不足这个比例就直接算看完（不必拖到 90%）</div></div>
      ${switchHtml('daemon_auto_start', isOn(s.daemon_auto_start), '启动软件时自动开启后台记录',
        '默认开启：打开本软件就自动拉起托盘守护并续记播放进度；关闭后不再自动启动，可在设置里随时改回')}
      ${switchHtml('recording_enabled', isOn(s.recording_enabled), '启用播放记录', '关闭后守护进程不再写入历史')}
      ${switchHtml('auto_sync_watched', isOn(s.auto_sync_watched ?? 1),
        '看完自动同步到看过的列表',
        '每判定看完一集就把这部作品补进「看过的列表」，打开该页时也会静默补一次，不需要再点按钮')}
      ${switchHtml('autostart', isOn(s.autostart_enabled), '开机自动启动后台记录', '写当前用户注册表 Run 项，无需管理员权限')}
    </div>
    </section>
    <section class="pane" data-pane="keys">
    <div class="card"><h3>播放控制键位</h3>
      <div class="notice">PotPlayer 不提供公开的运行时控制接口，播放/暂停、停止、倍速、全屏是把<b>快捷键投递到播放器窗口</b>实现的。
      不同版本默认键位可能不同，可在 PotPlayer 里按 F5 → 快捷键核对后在此修改。填的是键名（如 <span class="mono">SPACE</span> / <span class="mono">C</span> / <span class="mono">ENTER</span>），无效值会自动回退默认。</div>
      <div class="grid-2">
        <div class="field"><label>播放 / 暂停</label><input class="input" id="set-pot_key_play_pause" value="${esc(s.pot_key_play_pause || 'SPACE')}"></div>
        <div class="field"><label>停止</label><input class="input" id="set-pot_key_stop" value="${esc(s.pot_key_stop || 'S')}"></div>
        <div class="field"><label>加速</label><input class="input" id="set-pot_key_faster" value="${esc(s.pot_key_faster || 'C')}"></div>
        <div class="field"><label>减速</label><input class="input" id="set-pot_key_slower" value="${esc(s.pot_key_slower || 'X')}"></div>
        <div class="field"><label>恢复正常倍速</label><input class="input" id="set-pot_key_reset_speed" value="${esc(s.pot_key_reset_speed || 'Z')}"></div>
        <div class="field"><label>全屏（独立窗口时）</label><input class="input" id="set-pot_key_fullscreen" value="${esc(s.pot_key_fullscreen || 'ENTER')}"></div>
      </div>
      <div class="field"><label>倍速快捷键每次步进</label>
        <select class="input" id="set-pot_speed_step">
          <option value="0.25" ${String(s.pot_speed_step || '0.25') === '0.25' ? 'selected' : ''}>0.25×（默认，1.25 / 1.5 / 2.0 全部精确）</option>
          <option value="0.1" ${String(s.pot_speed_step) === '0.1' ? 'selected' : ''}>0.1×（1.25× 只能就近到 1.2 或 1.3）</option>
          <option value="0.5" ${String(s.pot_speed_step) === '0.5' ? 'selected' : ''}>0.5×</option>
        </select>
        <div class="tip">倍速下拉每次先按「恢复正常倍速」归 1.0，再按 N 次「加速」，结果与当前倍速无关。步进 0.1 时 1.25× 无法精确到达，界面会提示实际值。</div></div>
    </div>
    </section>
    <section class="pane" data-pane="match">
      <div class="btn-row" style="margin-bottom:12px">
        <button class="btn btn-sm" data-action="rematch">重新匹配未识别标题</button>
        <button class="btn btn-sm" data-action="rematch-force" title="清空刮削缓存后重新联网匹配，手改过的中文名不会被覆盖">强制重新刮削</button>
      </div>
    <div class="card"><h3>中文名自动匹配</h3>
      <div class="notice">只在<b>导入列表 / 扫描目录 / 手动点「重新匹配」</b>时执行，没有定时任务。
      顺序：内置离线词典 → 本地已学对照 → 在线 Bangumi（未命中且允许联网时才查）。结果当场入库并展示。
      导入预览里改过的中文名会被永久记住，下次自动命中。</div>
      <p class="hint" style="margin:0 0 12px">当前词典 ${num(d.alias_total)} 条 · 未匹配 ${num(d.unmatched)} 条 ·
        在线检索${d.online_available ? '已启用' : '已禁用或已降级（可在下方配置代理）'}</p>
      <div class="field"><label>列表展示标题</label>
        <select class="input" id="set-title_lang_pref">
          <option value="cn" ${s.title_lang_pref === 'cn' ? 'selected' : ''}>中文名优先（推荐）</option>
          <option value="orig" ${s.title_lang_pref === 'orig' ? 'selected' : ''}>原文名优先（日文 / 英文）</option>
        </select>
        <div class="tip">只影响列表和图卡的显示文字，不改已匹配的中文名，也不影响播放记录与历史。</div></div>
      <div class="field"><label>元数据来源策略</label>
        <select class="input" id="set-metadata_source">
          <option value="cache_first" ${s.metadata_source === 'cache_first' ? 'selected' : ''}>离线词典优先，未命中再联网（推荐）</option>
          <option value="online_first" ${s.metadata_source === 'online_first' ? 'selected' : ''}>导入时总是尝试联网校准</option>
          <option value="local_only" ${s.metadata_source === 'local_only' ? 'selected' : ''}>仅使用离线词典，完全不联网</option>
        </select></div>
      <div class="field"><label>HTTP 代理（可选）</label>
        <input class="input" id="set-http_proxy" placeholder="例如 http://127.0.0.1:7890" value="${esc(s.http_proxy)}">
        <div class="tip">本机直连境外元数据接口超时；填代理后保存设置，下次导入即可实时补全长尾作品。</div></div>
      <div class="field"><label>Bangumi API 地址</label>
        <input class="input" id="set-bangumi_base" value="${esc(s.bangumi_base)}"></div>
      <div class="field"><label>刮削请求间隔（毫秒）</label>
        <input class="input" type="number" min="0" max="5000" step="50" id="set-bangumi_rate_ms" value="${esc(s.bangumi_rate_ms)}">
        <div class="tip">任意两次在线请求的最小间隔，默认 250ms。调太小容易吃 429 限流，调太大会让批量匹配变慢。</div></div>
      <div class="field"><label>429 限流后退避（秒）</label>
        <input class="input" type="number" min="30" max="3600" step="10" id="set-bangumi_backoff_sec" value="${esc(s.bangumi_backoff_sec)}">
        <div class="tip">被 Bangumi 限流时暂停刮削的时长，到期自动恢复；不会像旧版那样永久熔断。</div></div>
      <div class="field"><label>未命中/失败结果缓存（小时）</label>
        <input class="input" type="number" min="1" max="720" step="1" id="set-online_negative_ttl_sec" value="${Math.round(Number(s.online_negative_ttl_sec || 0) / 3600)}">
        <div class="tip">「查不到」的结论保留多久再重试，默认 6 小时。填得越长越省流量，但新番补录后见效越慢。</div></div>
      <div class="field"><label>已命中结果缓存（天，0 = 永久）</label>
        <input class="input" type="number" min="0" max="3650" step="1" id="set-online_cache_ttl_days" value="${esc(s.online_cache_ttl_days)}">
        <div class="tip">已确认的匹配默认永久有效；想定期刷新可填天数，或点下方「强制重新刮削」一次性清空。</div></div>
    </div>
    </section>
    <section class="pane" data-pane="search">
    <div class="card"><h3>全盘快搜（Everything）</h3>
      <p class="hint">默认优先用 es.exe，其次 Everything 的 HTTP 服务；两者都没启用时自动降级为媒体库检索，功能始终可用。
        Everything 核心引擎闭源，仅 es.exe 命令行客户端开源（MIT），所以本软件通过调用它检索，而不是把搜索引擎编译进来。</p>
      <div class="field"><label>es.exe 路径（可选，留空即用默认）</label>
        <input class="input" id="set-everything_es_path" value="${esc(s.everything_es_path || '')}" placeholder="留空 = D:\\tool\\Everything\\es.exe">
        <div class="tip">留空会自动使用 D:\\tool\\Everything\\es.exe。全盘检索需要这个命令行工具：从 voidtools 官网
          「Downloads → Command Line Interface / ES」下载 ES 压缩包，把 es.exe 解压到该目录即可（需完整版 Everything，Lite 版不支持）。</div></div>
      <div class="field"><label>Everything HTTP 服务地址（可选）</label>
        <input class="input" id="set-everything_http_url" value="${esc(s.everything_http_url || '')}" placeholder="例如 http://127.0.0.1:8080">
        <div class="tip">在 Everything「选项 → HTTP 服务器」启用并设定端口（如 8080）。<b>本机 Everything 以服务模式 (-svc) 运行，es.exe 无法连它的 IPC，推荐改用这条 HTTP 通道。</b></div></div>
      <div class="field"><label>HTTP 服务用户名 / 密码（可选）</label>
        <div class="field-inline">
          <input class="input" id="set-everything_http_user" value="${esc(s.everything_http_user || '')}" placeholder="用户名（留空=无认证）">
          <input class="input" id="set-everything_http_pass" value="${esc(s.everything_http_pass || '')}" placeholder="密码" type="password">
        </div>
        <div class="tip">仅在 Everything 的 HTTP 服务设置了 Basic Auth 时填写；留空则不发送认证。</div></div>
      <div class="field"><label>Everything 主程序路径（可选，留空即用默认）</label>
        <input class="input" id="set-everything_app_path" value="${esc(s.everything_app_path || '')}" placeholder="留空 = D:\\tool\\Everything\\Everything.exe">
        <div class="tip">用于下面的「打开 Everything」快捷按钮；只在本机打开主程序窗口，不读取也不上传任何数据。</div></div>
      <div class="btn-row">
        <button class="btn btn-sm btn-primary" data-action="everything-open">打开 Everything</button>
        <button class="btn btn-sm" data-action="goto" data-view="quicksearch">去全盘快搜</button>
      </div>
    </div>
    </section>
    <section class="pane" data-pane="blacklist">
    <div class="card"><h3>视频黑名单</h3>
      <div class="notice">名称包含任一关键词的视频，会在<b>媒体库、剧集墙、扫描结果、看过的列表、
        播放历史、继续观看、追剧列表的本地匹配与全盘快搜</b>里默认不展示（不区分大小写）。
        它只是展示层过滤：<b>不删本地文件、不删播放记录、也不删追剧清单条目</b>，
        关掉开关后所有位置立刻恢复展示全部视频。</div>
      ${switchHtml('blacklist_enabled', isOn(s.blacklist_enabled), '启用黑名单过滤',
        '默认开启；关闭后所有位置正常展示全部视频')}
      <div class="field"><label>黑名单关键词（逗号 / 顿号 / 分号 / 换行分隔，不区分大小写）</label>
        <textarea class="input" id="set-video_blacklist" placeholder="例如：daas,sone,三上悠亚">${esc(s.video_blacklist || '')}</textarea>
        <div class="tip">按「名称包含」匹配：短英文词（如 jul / ipx / ure）可能误伤正常片名，
          发现误伤把它从词表里删掉即可。改完点上方「保存设置」，切换页面即生效。</div></div>
      <div class="field"><label>路径黑名单（每个路径一行，逗号 / 顿号 / 分号也可分隔）</label>
        <textarea class="input" id="set-video_blacklist_paths" placeholder="例如：D:\片库\里番&#10;E:\临时下载">${esc(s.video_blacklist_paths || '')}</textarea>
        <div class="tip">按「路径包含」匹配：填写一个目录或路径片段，该路径下的所有视频都不展示
          （写 D:\片库\里番 就隐藏这一整个目录）。斜杠方向、大小写不影响匹配。
          同样只是展示层过滤，<b>不删本地文件</b>；留空即不按路径屏蔽。</div></div>
    </div>
    </section>
    <section class="pane" data-pane="obsidian">
      <div class="btn-row" style="margin-bottom:12px">
        <button class="btn btn-sm" data-action="obsidian-sync">同步到 Obsidian</button>
        <button class="btn btn-sm" data-action="obsidian-open">打开笔记目录</button>
      </div>
    <div class="card"><h3>Obsidian 知识沉淀</h3>
      <div class="notice">把<b>开发流程、自测结果、优化路线图、功能缺口</b>自动写进 vault 下独立的
        <span class="mono">${esc(o.folder || 'Magic Video')}</span> 文件夹。只读你已有的笔记、只写这个文件夹；
        每篇笔记的「我的批注」区在同步时<b>原样保留</b>，可以直接在 Obsidian 里记想法。</div>
      <p class="hint" style="margin:0 0 12px">状态：${o.resolvable ? '<span class="badge green">可同步</span>' : '<span class="badge amber">需指定 vault</span>'}
        · 已生成 ${num(o.note_count)} 篇笔记 · 上次同步 ${esc(o.last_sync || '尚未同步')}
        ${o.last_test ? ` · 最近测试 <b>${num(o.last_test.total)}</b> 个用例${o.last_test.success ? '（全绿）' : '（未全绿）'}` : ''}</p>
      <div class="grid-2">
        <div class="field"><label>Obsidian vault 路径</label>
          <input class="input" id="set-obsidian_vault" value="${esc(o.configured_vault || o.auto_detected_vault || '')}" placeholder="例如 C:\\Users\\...\\Obsidian Vault">
          <div class="tip">检测到 ${num((o.vaults || []).length)} 个 vault；多个时不会自动猜，请在此明确指定。
            填一个新目录也可以，保存时会自动创建；创建不了会提示原因，已填内容不会丢。
            ${(o.vaults || []).map(v => `<br>· ${esc(v.path)}${v.open ? '（当前打开）' : ''}${v.exists ? '' : '（不存在）'}`).join('')}</div></div>
        <div class="field"><label>笔记文件夹（vault 内相对路径）</label>
          <input class="input" id="set-obsidian_folder" value="${esc(o.folder || 'Magic Video')}">
          <div class="tip">只会写这个文件夹，不会碰你已有的任何笔记。</div></div>
      </div>
      ${switchHtml('obsidian_auto_sync', isOn(o.auto_sync), '跑完单元测试自动同步', '命令行执行 cli.py test 通过后自动写入一次结果')}
    </div>
    </section>
    <section class="pane" data-pane="library">
    <div class="card"><h3>媒体库体检与路径重定位</h3>
      <p class="hint">移动硬盘换盘符、目录改名、网络盘掉线后，观看进度会完整保留——程序只把文件标为「缺失」，
        <b>绝不删记录、不动播放进度</b>。这里可以整体修正路径前缀（比逐个文件重关联可靠），
        也能在确认后隐藏长期找不回的文件（软删，插回硬盘扫描即可恢复）。</p>
      <div id="relocateBox" class="hint">点「检查媒体库」查看当前状态。</div>
      <div class="btn-row"><button class="btn" data-action="diagnose-library">检查媒体库</button></div>
    </div>
    </section>
    <section class="pane" data-pane="backup">
    <div class="card"><h3>数据备份与恢复</h3>
      <div class="notice">把播放记录、看过的列表、追剧清单、中文名对照等 9 张表导出成一个 JSON 文件。
        换机 / 换盘前先备份，误删也能恢复。<b>每次恢复前都会自动把当前库再备份一份</b>，恢复本身也可回退。</div>
      <div class="btn-row">
        <button class="btn btn-sm btn-primary" data-action="backup-export">导出备份</button>
        <button class="btn btn-sm" data-action="backup-list">查看已有备份</button>
      </div>
      <p class="hint" id="backupInfo" style="margin:8px 0 0">备份文件默认放在数据目录的 backups 文件夹。</p>
      <div class="field"><label>从备份文件恢复</label>
        <div class="btn-row">
          <input class="input" id="backupPath" placeholder="粘贴备份 JSON 的完整路径">
          <button class="btn btn-sm" data-action="backup-restore-merge">仅新增</button>
          <button class="btn btn-sm" data-action="backup-restore-overwrite">覆盖</button>
        </div>
        <div class="tip">「仅新增」只补缺失数据、不改现有记录；「覆盖」用备份整库替换当前数据。</div></div>
    </div>
    <div class="card"><h3>导出表格 / NFO</h3>
      <div class="notice">给 Excel 或 Kodi 用的导出，<b>只写数据目录的 exports 文件夹，绝不写进视频目录</b>。
        CSV 带 UTF-8 BOM，双击就能用 Excel 打开且中文不乱码。</div>
      <div class="btn-row">
        <button class="btn btn-sm" data-action="export-csv" data-kind="history">历史记录 CSV</button>
        <button class="btn btn-sm" data-action="export-csv" data-kind="watched">看过的列表 CSV</button>
        <button class="btn btn-sm" data-action="export-csv" data-kind="media">媒体库 CSV</button>
        <button class="btn btn-sm" data-action="export-nfo">导出 NFO</button>
        <button class="btn btn-sm" data-action="open-export-folder">打开导出目录</button>
      </div>
      <p class="hint" id="exportInfo" style="margin:8px 0 0">导出文件默认放在数据目录的 exports 文件夹。</p>
    </div>
    </section>
    <section class="pane" data-pane="about">
      <div class="card"><h3>外观与窗口</h3>
        <div class="field"><label>主窗口尺寸</label>
          <div class="field-inline">
            <input class="input" type="number" id="set-window_width" value="${esc(s.window_width)}">
            <input class="input" type="number" id="set-window_height" value="${esc(s.window_height)}">
          </div><div class="tip">下次启动生效</div></div>
        <div class="field"><label>展示风格</label>
          <div class="tip">点右上角「深色 / 浅色」即可切换黑白两套主题，设置会保存到本机数据库。</div></div>
        <div class="field"><label>海报每行数量</label>
          <select class="input" id="set-poster_columns">
            ${option(0, '自动铺满（按窗口宽度）', s.poster_columns ?? 0)}
            ${option(3, '每行 3 张（封面最大）', s.poster_columns)}
            ${option(4, '每行 4 张', s.poster_columns)}
            ${option(5, '每行 5 张', s.poster_columns)}
            ${option(6, '每行 6 张', s.poster_columns)}
            ${option(7, '每行 7 张', s.poster_columns)}
            ${option(8, '每行 8 张', s.poster_columns)}
            ${option(9, '每行 9 张', s.poster_columns)}
            ${option(10, '每行 10 张（封面最小）', s.poster_columns)}
          </select>
          <div class="tip">剧集墙、媒体库封面墙、看过的列表卡片都按此每行数量展示；数字越小封面越大。窗口最大化后如果封面太小，调小这个数值即可。</div></div>
      </div>
      <div class="card"><h3>数据目录</h3>
        <div class="btn-row">
          <button class="btn btn-sm" data-action="open-data">打开数据目录</button>
        </div>
        <p class="hint" style="margin:10px 0 0">数据库：<span class="mono">${esc(s.db_path || '')}</span> · 所有数据仅保存在本机，不会上传。</p>
      </div>
    </section>`;
  switchSettingsTab(settingsTab);
}

let lastMissingIds = [];

function renderDiagnose(data) {
  const box = document.getElementById('relocateBox');
  if (!box) return;
  const dirs = data.directories || [];
  const rows = dirs.map(d => `<tr>
      <td class="mono" style="font-size:12px">${esc(d.path)}</td>
      <td>${d.reachable ? '<span class="badge green">可达</span>' : '<span class="badge amber">不可达</span>'}</td>
      <td>${num(d.files)}</td>
      <td>${d.missing ? `<span class="badge amber">${num(d.missing)}</span>` : '—'}</td>
      <td>${d.last_scan_at ? esc(shortDate(d.last_scan_at)) : '—'}</td>
    </tr>`).join('');
  box.innerHTML = `<div class="table-wrap"><table><thead><tr>
      <th>目录</th><th>状态</th><th>文件数</th><th>缺失</th><th>上次扫描</th></tr></thead>
      <tbody>${rows || '<tr><td colspan="5">还没有添加目录</td></tr>'}</tbody></table></div>
    ${data.total_missing ? `
      <div class="notice" style="margin-top:12px">共 <b>${num(data.total_missing)}</b> 个文件标记为缺失
        （观看进度与历史仍完整保留）。若原因是盘符变化 / 目录改名，填新旧前缀整体修正：</div>
      <div class="field"><label>原路径前缀</label>
        <input class="input" id="relocOld" placeholder="例如 D:\\Anime"></div>
      <div class="field"><label>新路径前缀</label>
        <input class="input" id="relocNew" placeholder="例如 E:\\Anime"></div>
      <div class="btn-row">
        <button class="btn btn-primary" data-action="preview-relocate">预览影响</button>
        <button class="btn" data-action="dismiss-missing">隐藏这些缺失文件</button>
      </div>
      <div id="relocPreview"></div>`
      : '<p class="hint" style="margin-top:10px">没有缺失文件，无需重定位。</p>'}`;
  lastMissingIds = data.missing_ids || [];
}

// ---------- 剧集墙：卡片式展示（参考 SeedHub / AGE动漫 的作品墙） ----------
// editMode=false 为默认「纯查看」：卡片不出现改名/评分/设定封面/清理按钮；
// 切到「编辑模式」才显示这些动作。两种模式都不再放「继续观看」跳转行（总览页保留）。
let posterState = { keyword: '', cards: [], seasonCards: [], metas: {},
  mode: 'work', editMode: false, covers: {}, status: {}, loading: false,
  source: 'all', match_state: '' };
let posterLoadSeq = 0;   // 增量重绘的竞态守卫：只有最新一次加载的封面回调才作数
let esState = { keyword: '', rows: [], source: '', hint: '' };
let procPollTimer = null;

// 追剧列表：一次载入全量后本地过滤；open 记住哪些行展开了本地文件
let watchlistState = { items: [], keyword: '', open: new Set(), loading: false,
  downloaded: 0, pending: 0, matched: 0 };
// 最近一次全量数据：切回追剧列表先本地重绘，再后台刷新，避免每次都等 IPC + 全量 DOM。
let watchlistCache = { data: null, at: 0, fp: '' };
function watchlistFingerprint(data) {
  return JSON.stringify([data && data.items, num(data && data.downloaded),
    num(data && data.pending), num(data && data.matched)]);
}
let procState = { daemon: {}, covers: {}, cover_dir: '', remote: {} };

// 封面抓取进度只属于「后台进程」页：停留在该页时才轮询，离开立刻停，不是常驻定时任务
function procPollStart() {
  if (procPollTimer) return;
  procPollTimer = setInterval(async () => {
    if (currentView !== 'processes') {
      clearInterval(procPollTimer); procPollTimer = null;
      return;
    }
    await loadProcessStatus();
  }, 2000);
}

// 卡片右上角的「是否看过」角标：状态由后端 _watch_state() 算好，
// 这里只负责文案与配色，不在前端重算优先级（两处判断迟早会不一致）。
function posterStateTag(card) {
  const total = num(card.file_count);
  const watched = num(card.watched_count);
  switch (card.watch_state) {
    case 'done':
      return `<span class="poster-state is-done" title="本地 ${total} 集全部看完">✓ 已看完</span>`;
    case 'partial':
      return `<span class="poster-state is-part" title="本地 ${total} 集已看完 ${watched} 集">已看 ${watched}/${total}</span>`;
    case 'watching':
      return `<span class="poster-state is-watching" title="有 ${num(card.playing_count)} 集看了一半">在看</span>`;
    case 'listed':
      return '<span class="poster-state is-listed" title="在「看过的列表」里记录为看过（本地可能还没播放记录）">看过</span>';
    default:
      return '<span class="poster-state is-none" title="还没有看过">未看</span>';
  }
}

// editMode 由调用方传入：剧集墙读 posterState.editMode，媒体库读 fileListState.editMode，
// 两个页面各自独立记忆，避免在媒体库切了模式把剧集墙也一起改掉。
function posterCardHtml(card, cover, editMode = posterState.editMode) {
  const art = cover
    ? `<img class="poster-art" data-cover-title="${esc(card.title)}" src="${cover}" alt="${esc(card.title)}" loading="lazy">`
    : `<div class="poster-art poster-placeholder"><span>${esc((card.title || '?').slice(0, 2))}</span></div>`;
  // 作品标注（P2-4）：评分与标签都挂在作品上，季卡片共用同一个 key
  const metaKey = card.work_key || card.group_id || card.title;
  const meta = posterState.metas[metaKey] || {};
  const stars = meta.rating ? `<span class="poster-tag" title="我的评分">★ ${num(meta.rating)}</span>` : '';
  const tagList = String(meta.tags || '').split(',').filter(Boolean).slice(0, 3)
    .map(t => `<span class="poster-tag">${esc(t)}</span>`).join('');
  // 评分 / 设定封面只是本地记录，跟「有没有下载」无关：两种卡片都在编辑模式下给。
  const metaButtons = editMode ? `
        <button class="btn btn-sm" data-action="rate-work" data-node="${esc(metaKey)}"
          data-name="${esc(card.work_title || card.title)}" data-rating="${num(meta.rating)}"
          data-tags="${esc(meta.tags || '')}" title="给这部作品打分、加标签（纯本地保存）">评分</button>
        <button class="btn btn-sm" data-action="set-cover" data-name="${esc(card.title)}"
          title="自动抓错图时，粘贴/选择/填网址手动设定这张封面">设定封面</button>` : '';
  // 「看过的列表」里本地没文件的作品：没有集可看、没有文件可清理，但**改名 / 评分 /
  // 设定封面必须能用**（用户要求）。改名改的是 watched_list 的记录，走
  // rename-watched-group（整组一起改，避免一张卡裂成两张），并且连中文名一起改，
  // 因为合成卡的展示名就是 title_cn。
  if (card.readonly) {
    const ids = (card.watched_ids && card.watched_ids.length ? card.watched_ids : [card.id])
      .map(v => num(v)).filter(v => v > 0);
    const renameBtn = editMode && ids.length ? `
        <button class="btn btn-sm" data-action="rename-watched-group" data-key="${esc(card.title)}"
          data-ids="${esc(ids.join(','))}" data-sync-cn="1"
          title="修改这部作品在软件里显示的名称；同一作品的多条记录一起改">改名</button>` : '';
    return `<div class="poster-card is-readonly" data-title="${esc(card.title)}">${art}${posterStateTag(card)}
      <div class="poster-body">
        <div class="poster-title" title="${esc(card.title)}">${esc(card.title)}</div>
        <div class="poster-meta">看过 · 本地暂无文件</div>
        <div class="poster-tags">${stars}${tagList}</div>
        <div class="poster-actions">${renameBtn}${metaButtons}</div>
      </div></div>`;
  }
  const seasons = card.season_count > 1 && posterState.mode !== 'season'
    ? `<span class="poster-tag">${card.season_count} 季</span>` : '';
  const progress = card.playing_count ? `<span class="poster-tag amber">在看 ${num(card.playing_count)}</span>` : '';
  // 用户要求：剧集墙不放「播放下一集」；「查看分集」必须带着搜索词跳过去，
  // 否则切到媒体库后满屏文件，忘了自己是从哪部作品点进来的。
  // 纯查看模式（默认）只留「查看分集」这个只读入口；改名 / 清理 / 评分 / 设定封面
  // 这些编辑动作统一收进「编辑模式」，避免浏览时误点，也让墙看起来更干净。
  const cleanup = card.all_done && num(card.removable_count) > 0
    ? `<button class="btn btn-sm btn-danger" data-action="delete-series-files"
        data-node="${esc(card.group_id)}" title="整部已看完：把本地文件移入回收站，观看记录保留">清理本地文件</button>`
    : '';
  const removedTag = card.all_done && num(card.removable_count) === 0
    ? '<span class="poster-tag amber">本地文件已移除</span>' : '';
  const editButtons = editMode ? `
        <button class="btn btn-sm" data-action="rename-work" data-node="${esc(card.group_id)}"
          data-name="${esc(card.title)}" title="修改这部作品在软件里显示的名称">改名</button>${cleanup}${metaButtons}` : '';
  return `<div class="poster-card" data-title="${esc(card.title)}">${art}${posterStateTag(card)}
    <div class="poster-body">
      <div class="poster-title" title="${esc(card.title)}">${esc(card.title)}</div>
      <div class="poster-meta">${num(card.file_count)} 集</div>
      <div class="poster-tags">${seasons}${progress}${removedTag}${stars}${tagList}</div>
      <div class="poster-actions">${editButtons}
        <button class="btn btn-sm" data-action="goto" data-view="library"
          data-keyword="${esc(card.search_keyword || card.title)}">查看分集</button></div>
    </div></div>`;
}

function renderPosterCards() {
  const box = document.getElementById('posterGrid');
  if (!box) return;
  const kw = posterState.keyword.trim().toLowerCase();
  const source = posterState.mode === 'season' ? posterState.seasonCards : posterState.cards;
  const cards = kw ? source.filter(c => c.title.toLowerCase().includes(kw)) : source;
  const count = document.getElementById('posterCount');
  if (count) {
    // 「未看」数量放在汇总里：整墙一百多张卡片，光靠角标数不过来
    const unseen = cards.filter(c => (c.watch_state || 'none') === 'none').length;
    const unit = posterState.mode === 'season' ? '季' : '部作品';
    count.textContent = `${cards.length} ${unit} · 未看 ${unseen} · 已有封面 ${Object.keys(posterState.covers).length} 张`;
  }
  box.innerHTML = cards.length
    ? cards.map(c => posterCardHtml(c, posterState.covers[c.title])).join('')
    : empty('还没有作品卡片', '先在「扫描目录」添加视频目录；抓取封面后会显示海报');
}

function renderCoverStatus() {
  const el = document.getElementById('coverStatusText');
  if (!el) return;
  const bar = document.getElementById('coverProgress');
  const s = procState.covers || posterState.status || {};
  if (s.running) {
    el.textContent = `后台抓取中… ${num(s.done)} / ${num(s.total)}（成功 ${num(s.ok)} · 失败 ${num(s.failed)}）`
      + (s.current ? ` · 当前：${s.current}` : '');
    if (bar) {
      bar.style.display = '';
      bar.max = Math.max(1, num(s.total));
      bar.value = num(s.done);
    }
  } else {
    el.textContent = `已缓存 ${num(s.cached)} 张封面${s.finished_at ? ` · 上次任务成功 ${num(s.ok)} / ${num(s.total)}` : ''}`;
    if (bar) { bar.style.display = 'none'; bar.value = 0; }
  }
}

async function loadPosterWall() {
  if (posterState.loading) return;
  posterState.loading = true;
  const seq = ++posterLoadSeq;
  try {
    const data = await call('get_poster_wall', { keyword: posterState.keyword,
      source: posterState.source, match_state: posterState.match_state });
    if (seq !== posterLoadSeq) return;   // 期间又发起了一次加载，丢弃这次旧结果
    posterState.cards = data.cards || [];
    posterState.seasonCards = data.season_cards || [];
    // data.covers 是「标题→封面文件名」，不能直接当 img src。先渲染整墙占位，
    // 不再等 get_work_meta + coverUris 两轮 await 全部结束才出画面（旧做法整墙空白像卡死）。
    posterState.covers = {};
    posterState.status = data.cover_status || {};
    renderPosterCards();
    renderCoverStatus();
    // 作品标注 + 封面 data URI 并行补齐，到位后只重绘一次。
    const keys = [...new Set((posterState.cards || []).map(c => c.work_key).filter(Boolean))];
    const titles = Object.keys(data.covers || {});
    const jobs = [];
    if (keys.length) {
      jobs.push(call('get_work_meta', keys.slice(0, 500)).then(meta => {
        posterState.metas = (meta && meta.items) || {};
      }).catch(() => {}));
    }
    if (titles.length) {
      // 每批封面到位就增量重绘一次：首次生成缩略图时用户能看到卡片逐批出图，
      // 而不是对着空占位等 6 秒。seq 守卫保证切页/重载后旧回调不会覆盖新状态。
      jobs.push(coverUris(titles, partial => {
        if (seq !== posterLoadSeq || currentView !== 'posters') return;
        posterState.covers = partial;
        renderPosterCards();
      }).then(got => { posterState.covers = got; }).catch(() => {}));
    }
    if (jobs.length) {
      await Promise.all(jobs);
      if (seq === posterLoadSeq) renderPosterCards();
    }
  } catch (err) {
    const box = document.getElementById('posterGrid');
    if (box) box.innerHTML = empty('剧集墙加载失败', String(err && err.message || err));
  } finally {
    posterState.loading = false;
  }
}

// 设定 / 清除单张封面后只刷新这一张卡，不重载整墙。
// 旧做法 invalidateCoverCache() 全清 + loadPosterWall() 会让 200+ 张封面的 data URI
// 一次性重传、后端整墙签名重算、整墙 DOM 重建——既慢又打断正在进行的其它编辑。
async function refreshPosterCoverCard(title) {
  if (!title) return;
  invalidateCoverCache(title);                  // 只失效这一张，其余封面缓存全部保留
  let got = {};
  try { got = await coverUris([title]); } catch (e) { /* 降级：保留原图 */ }
  const cover = got[title] || '';
  if (cover) posterState.covers[title] = cover;
  else delete posterState.covers[title];
  // 媒体库封面墙（#fileListBox）共用同一套卡片 DOM 与同一张封面缓存，一起更新，
  // 否则设定完素材回到媒体库又被打回占位图。
  const libCovers = fileListCache.data && fileListCache.data.covers;
  if (libCovers) {
    if (cover) libCovers[title] = cover;
    else delete libCovers[title];
  }
  // 看过的列表卡片墙用的是另一份缓存（watchedCovers），同样只动这一张
  if (cover) watchedCovers[title] = cover;
  else delete watchedCovers[title];
  const art = cover
    ? `<img class="poster-art" src="${cover}" alt="${esc(title)}" loading="lazy">`
    : `<div class="poster-art poster-placeholder"><span>${esc((title || '?').slice(0, 2))}</span></div>`;
  for (const grid of [document.getElementById('posterGrid'), document.getElementById('fileListBox'),
    document.getElementById('watchedCards')]) {
    if (!grid) continue;
    const card = [...grid.querySelectorAll('.poster-card')]
      .find(el => el.dataset.title === title);
    const old = card && card.querySelector('.poster-art');
    if (old) old.outerHTML = art;
  }
  const count = document.getElementById('posterCount');
  if (count) count.textContent = count.textContent.replace(
    /已有封面 \d+ 张/, `已有封面 ${Object.keys(posterState.covers).length} 张`);
  const libCount = document.getElementById('fileListCount');
  if (libCount && libCovers) libCount.textContent = libCount.textContent.replace(
    /已有封面 \d+ 张/, `已有封面 ${Object.keys(libCovers).length} 张`);
}

// ---------- 观影报告（P2-1）+ 观看日历（P2-4） ----------
let statsState = { days: 30, month: '', data: null, calendar: null };

function statsBars(daily) {
  if (!daily || !daily.length) return empty('这段时间没有观看记录', '去看几集，这里就会有数据');
  const max = Math.max(1, ...daily.map(d => num(d.minutes)));
  return `<div class="stat-bars">${daily.map(d => {
    const h = Math.max(2, Math.round((num(d.minutes) / max) * 100));
    const est = num(d.estimated);
    const title = `${d.date} · ${d.minutes} 分钟 · ${d.sessions} 次${est ? ' · 含 ' + est + ' 次估算' : ''}`;
    return `<div class="stat-bar" title="${esc(title)}">
      <div class="stat-bar-fill" style="height:${h}%"></div>
      <span class="stat-bar-label">${Number(d.date.slice(8))}${est ? '<em style="font-size:9px;font-style:normal;opacity:.7">估</em>' : ''}</span></div>`;
  }).join('')}</div>`;
}

function calendarHtml(cal) {
  if (!cal || !cal.days) return '';
  const [y, m] = String(cal.month || '').split('-').map(Number);
  if (!y || !m) return '';
  const first = new Date(y, m - 1, 1);
  const daysInMonth = new Date(y, m, 0).getDate();
  // 周一为一周开始：JS 的 getDay() 周日是 0
  const lead = (first.getDay() + 6) % 7;
  const byDay = {};
  (cal.days || []).forEach(d => { byDay[Number(d.day)] = d; });
  const maxMin = Math.max(1, ...(cal.days || []).map(d => num(d.minutes)));
  const cells = [];
  for (let i = 0; i < lead; i++) cells.push('<div class="cal-cell is-empty"></div>');
  for (let day = 1; day <= daysInMonth; day++) {
    const hit = byDay[day];
    const level = hit ? Math.min(4, Math.ceil((num(hit.minutes) / maxMin) * 4)) : 0;
    cells.push(`<div class="cal-cell${level ? ' lv' + level : ''}"
      title="${hit ? `${hit.date} · ${hit.minutes} 分钟 · ${esc(hit.top_title || '')}${num(hit.estimated) ? ' · 含估算' : ''}` : `${cal.month}-${String(day).padStart(2, '0')} 无记录`}">
      <span>${day}</span>${hit ? `<b>${num(hit.estimated) ? '~' : ''}${Math.round(num(hit.minutes))}</b>` : ''}</div>`);
  }
  const heads = ['一', '二', '三', '四', '五', '六', '日']
    .map(h => `<div class="cal-head">${h}</div>`).join('');
  return `${heads}${cells.join('')}`;
}

function renderStatsBody() {
  const data = statsState.data || {};
  const totals = data.totals || {};
  const comp = data.completion || {};
  const bar = document.getElementById('statsBody');
  if (!bar) return;
  const est = num(totals.estimated_sessions);
  bar.innerHTML = `
    <div class="stats">
      <div class="stat"><span>有效时长</span><b>${num(totals.minutes)} 分钟</b>
        <small>${num(totals.hours)} 小时${est ? ' · 含 ' + est + ' 次估算' : ''}</small></div>
      <div class="stat"><span>有看片的天数</span><b>${num(totals.active_days)} 天</b>
        <small>近 ${num(totals.span_days)} 天</small></div>
      <div class="stat"><span>日均（按有看的天）</span><b>${num(totals.avg_minutes_per_active_day)} 分钟</b>
        <small>共 ${num(totals.sessions)} 次会话</small></div>
      <div class="stat"><span>完成率</span><b>${num(comp.rate)}%</b>
        <small>${num(comp.completed)} / ${num(comp.files)} 个文件</small></div>
    </div>
    <h3 style="margin-top:18px">每日时长</h3>
    ${statsBars(data.daily)}
    <h3 style="margin-top:18px">看得最多的作品</h3>
    ${(data.by_work || []).length ? `<div class="list">${data.by_work.map((w, i) => `<div class="item">
      <div class="thumb">${i + 1}</div>
      <div class="body"><div class="name">${esc(w.title)}</div>
        <div class="meta">${num(w.files)} 个文件 · ${num(w.sessions)} 次会话 · 最近 ${esc(shortDate(w.last_at) || '—')}</div></div>
      <div class="right"><b>${num(w.minutes)}</b> 分钟${num(w.estimated) ? ' <span class="badge amber">估</span>' : ''}</div></div>`).join('')}</div>`
      : empty('还没有足够的数据', '看几集之后这里会按作品汇总')}
    <p class="hint" style="margin-top:10px">${esc(data.note || '')}</p>`;
}

function renderCalendarBody() {
  const box = document.getElementById('calendarBox');
  if (!box) return;
  const cal = statsState.calendar || {};
  box.innerHTML = `<div class="cal-month">
      <button class="btn btn-sm" data-action="calendar-shift" data-step="-1">上一月</button>
      <b>${esc(cal.month || '')}</b>
      <button class="btn btn-sm" data-action="calendar-shift" data-step="1">下一月</button>
      <span class="hint" style="margin:0">本月共 ${num(cal.total_minutes)} 分钟${num(cal.estimated_sessions) ? '（含 ' + num(cal.estimated_sessions) + ' 次估算）' : ''}</span>
    </div>
    <div class="cal-grid">${calendarHtml(cal)}</div>`;
}

async function loadStats() {
  const [data, cal] = await Promise.all([
    call('get_watch_stats', statsState.days),
    call('get_watch_calendar', statsState.month || ''),
  ]);
  statsState.data = data || {};
  statsState.calendar = cal || {};
  if (!statsState.month && cal && cal.month) statsState.month = cal.month;
  renderStatsBody();
  renderCalendarBody();
}

async function renderStats() {
  setContent(`<div class="card"><div class="section-head"><h3>观影报告</h3>
      <span class="badge blue" id="statsRange">近 ${num(statsState.days)} 天</span></div>
    <div class="watched-toolbar">
      ${[7, 30, 90].map(d => `<button class="btn btn-sm ${statsState.days === d ? 'btn-primary' : ''}"
        data-action="stats-range" data-days="${d}">近 ${d} 天</button>`).join('')}
      <button class="btn btn-sm" data-action="stats-refresh">刷新</button>
    </div>
    <div id="statsBody">${empty('正在统计', '读取观看会话…')}</div>
  </div>
  <div class="card"><h3>观看日历</h3>
    <p class="hint">颜色越深表示那天看得越多；悬停可看具体分钟数与看的是哪部。</p>
    <div id="calendarBox"></div>
  </div>`);
  await loadStats();
}

async function renderPosters() {
  setContent(`<div class="card"><div class="section-head"><h3>剧集墙</h3>
      <span class="badge blue" id="posterCount">正在统计…</span></div>
    <p class="hint">按作品展示海报、季数与分集入口。默认合并本地作品与「看过的列表」里还没下载的作品；
      可用来源 / 状态筛选。<b>纯查看模式</b>只展示海报与「查看分集」，切到<b>编辑模式</b>才出现改名 / 评分 / 设定封面 / 清理按钮。
      点「查看分集」会带着作品名跳到媒体库，不用再手动输一次。封面的后台抓取与进度在左侧<b>「后台进程」</b>页。</p>
    <div class="watched-toolbar">
      <input class="input" id="posterSearch" placeholder="搜索作品名…" value="${esc(posterState.keyword)}" autocomplete="off">
      <select class="input poster-filter" id="posterSource" title="只看本地有文件的作品，或只看看过列表里还没下载的作品">
        ${option('all', '全部来源', posterState.source)}
        ${option('local', '本地有文件', posterState.source)}
        ${option('watched', '看过列表', posterState.source)}
      </select>
      <select class="input poster-filter" id="posterMatch" title="按中文名匹配与封面状态筛选">
        ${option('', '全部状态', posterState.match_state)}${option('matched', '已匹配中文', posterState.match_state)}
        ${option('unmatched', '未匹配中文', posterState.match_state)}${option('progress', '有播放进度', posterState.match_state)}
        ${option('with_cover', '有封面', posterState.match_state)}${option('no_cover', '没封面', posterState.match_state)}
      </select>
      <button class="btn btn-sm ${posterState.mode === 'work' ? 'btn-primary' : ''}" data-action="poster-mode" data-mode="work">按作品</button>
      <button class="btn btn-sm ${posterState.mode === 'season' ? 'btn-primary' : ''}" data-action="poster-mode" data-mode="season">按季</button>
      <button class="btn btn-sm ${!posterState.editMode ? 'btn-primary' : ''}" data-action="poster-edit-mode" data-edit="0" title="只浏览海报与分集，不显示改名 / 设定封面等按钮">纯查看</button>
      <button class="btn btn-sm ${posterState.editMode ? 'btn-primary' : ''}" data-action="poster-edit-mode" data-edit="1" title="显示改名 / 评分 / 设定封面 / 清理按钮">编辑模式</button>
      <select class="input poster-filter" id="posterCols" title="一行展示几部作品；数字越小海报越大，窗口最大化后建议调小">
        ${option(0, '每行：自动', posterColumns)}${option(3, '每行 3 张', posterColumns)}
        ${option(4, '每行 4 张', posterColumns)}${option(5, '每行 5 张', posterColumns)}
        ${option(6, '每行 6 张', posterColumns)}${option(7, '每行 7 张', posterColumns)}
        ${option(8, '每行 8 张', posterColumns)}${option(9, '每行 9 张', posterColumns)}
        ${option(10, '每行 10 张', posterColumns)}
      </select>
    </div>
    <div id="posterGrid" class="poster-grid">${empty('正在加载剧集墙', '读取媒体库分组…')}</div>
  </div>`);
  await loadPosterWall();
  const input = document.getElementById('posterSearch');
  if (input) input.focus();
}

// 全盘快搜是左侧独立入口，不再挂在剧集墙下面：搜索框、结果、通道状态都在自己这一页
async function renderQuickSearch() {
  setContent(`<div class="card"><div class="section-head"><h3>全盘快搜（Everything）</h3>
      <span class="badge blue" id="esSourceBadge">检测检索通道…</span></div>
    <p class="hint">按文件名关键词搜整台电脑的视频，结果可直接「播放 / 续播」。优先用 es.exe，其次 Everything 的 HTTP 服务；
      两者都没启用时<b>自动降级为媒体库检索</b>（只搜本软件已扫描的文件），功能始终可用。通道在「设置 → 全盘快搜」里配置。</p>
    <div class="watched-toolbar">
      <input class="input" id="esSearch" placeholder="输入文件名关键词，回车检索…" value="${esc(esState.keyword)}" autocomplete="off">
      <button class="btn btn-sm btn-primary" data-action="es-search">检索</button>
      <button class="btn btn-sm" data-action="everything-open">打开 Everything</button>
      <button class="btn btn-sm" data-action="goto" data-view="settings">检索设置</button>
      <span class="hint" id="esHint"></span>
    </div>
    <div id="esResults" class="list"></div>
  </div>
  <div id="esDegraded"></div>`);
  renderEsResults();
  const input = document.getElementById('esSearch');
  if (input) input.focus();
  try {
    const cap = await call('everything_capabilities');
    const badge = document.getElementById('esSourceBadge');
    if (!badge) return;
    badge.textContent = cap.es_available ? 'es.exe · 全盘检索'
      : cap.http_configured ? 'Everything HTTP · 全盘检索'
        : '媒体库检索（降级）';
    if (!cap.es_available && !cap.http_configured) {
      badge.title = '未检测到 es.exe，也未配置 HTTP 服务；检索范围仅限本程序媒体库。'
        + '到「设置 → 全盘快搜」下载 es.exe 或启用 HTTP 即可升级为整机检索。';
    }
    // 降级时必须把「为什么降级 + 怎么修」写在页面上，不能只藏在 tooltip 里
    const box = document.getElementById('esDegraded');
    if (box && cap.degraded) {
      const steps = (cap.http_enable_steps || []).map((s, i) => `<li>${esc(s)}</li>`).join('');
      box.innerHTML = `<div class="card"><div class="notice warn">
        <b>当前是「媒体库检索」，只搜本软件已扫描到的文件，不是整台电脑。</b><br>
        原因：${esc(cap.degraded_reason || '未检测到 Everything 检索通道')}</div>
        <p class="hint">想恢复整机检索，二选一即可：</p>
        <ol class="hint" style="margin:4px 0 0 18px">${steps}</ol>
        <div class="btn-row" style="margin-top:10px">
          <button class="btn btn-sm btn-primary" data-action="goto" data-view="settings">去设置里启用</button>
          <button class="btn btn-sm" data-action="everything-open">打开 Everything</button>
        </div></div>`;
    }
    // 主程序不存在时把快捷按钮置灰，避免点了只弹错误
    const openBtn = document.querySelector('[data-action="everything-open"]');
    if (openBtn && !cap.installed) {
      openBtn.disabled = true;
      openBtn.title = '未找到 Everything 主程序，可在「设置 → 全盘快搜」里指定路径';
    }
  } catch (e) { /* 能力探测失败不影响检索 */ }
}

// ---- 网页搜索：抓 AGE动漫 / Seeduck 的搜索结果，标来源、点开走系统浏览器 ----
const webState = {
  keyword: '', items: [], errors: {}, links: {}, query: '', loading: false, source: 'all',
};

function webItems() {
  if (webState.source === 'all') return webState.items;
  return webState.items.filter(it => it.source === webState.source);
}

function webCardHtml(it) {
  const art = it.cover
    ? `<img class="poster-art" src="${esc(it.cover)}" alt="${esc(it.title)}" loading="lazy"
         referrerpolicy="no-referrer">`
    : `<div class="poster-art poster-placeholder"><span>${esc((it.title || '?').slice(0, 2))}</span></div>`;
  return `<div class="poster-card">
    ${art}
    <div class="poster-body">
      <div class="poster-title" title="${esc(it.title)}">${esc(it.title)}</div>
      <div class="poster-tags">
        <span class="poster-tag ${it.source === 'seeduck' ? 'amber' : ''}">${esc(it.source_label)}</span>
      </div>
      ${it.meta ? `<div class="poster-meta">${esc(it.meta)}</div>` : ''}
      <div class="poster-actions">
        <button class="btn btn-sm btn-primary" data-action="web-open" data-url="${esc(it.url)}"
          title="用系统默认浏览器打开详情页">打开网页</button>
      </div>
    </div></div>`;
}

function renderWebResults() {
  const box = document.getElementById('webResults');
  if (!box) return;
  const hint = document.getElementById('webHint');
  const items = webItems();
  if (hint) {
    const parts = [];
    if (webState.keyword) parts.push(`关键词「${esc(webState.keyword)}」`);
    parts.push(`${items.length} 个结果`);
    const errs = Object.entries(webState.errors || {});
    if (errs.length) parts.push(errs.map(([k, v]) => `${k === 'agedm' ? 'AGE' : 'Seeduck'}：${v}`).join('；'));
    hint.innerHTML = parts.join(' · ');
  }
  if (!items.length) {
    box.innerHTML = webState.keyword
      ? empty('这个关键词没搜到结果', '换个写法试试，或直接点上面的站点按钮去站内搜索')
      : empty('输入关键词开始搜索', '同时检索 AGE动漫 与 Seeduck，结果标明来源');
    return;
  }
  box.innerHTML = `<div class="poster-grid">${items.map(webCardHtml).join('')}</div>`;
}

async function renderWebSearch() {
  const sources = [['all', '全部来源'], ['agedm', 'AGE动漫'], ['seeduck', 'Seeduck']];
  setContent(`<div class="card"><div class="section-head"><h3>网页搜索</h3>
      <span class="badge blue">AGE动漫 + Seeduck</span></div>
    <p class="hint">直接检索两个站点的搜索结果，卡片上标明来源；点「打开网页」用系统默认浏览器打开详情页。
      站点改版或网络不通时，仍可用下面的站点按钮直接去站内搜索。</p>
    <div class="watched-toolbar">
      <input class="input" id="webSearch" placeholder="输入动漫名，回车搜索…"
        value="${esc(webState.query || '')}" autocomplete="off">
      <button class="btn btn-sm btn-primary" data-action="web-search">搜索</button>
      <button class="btn btn-sm" data-action="web-link" data-source="agedm">去 AGE 搜索</button>
      <button class="btn btn-sm" data-action="web-link" data-source="seeduck">去 Seeduck 搜索</button>
    </div>
    <div class="btn-row" id="webFilters">
      ${sources.map(([id, label]) => `<button class="btn btn-sm ${webState.source === id ? 'btn-primary' : ''}"
        data-action="web-filter" data-source="${id}">${label}</button>`).join('')}
    </div>
    <p class="hint" id="webHint"></p>
    <div id="webResults"></div>
  </div>`);
  renderWebResults();
  const input = document.getElementById('webSearch');
  if (input) input.focus();
}

function renderEsResults() {
  const box = document.getElementById('esResults');
  if (!box) return;
  const hint = document.getElementById('esHint');
  if (hint) hint.textContent = esState.hint ? `来源：${esState.source} · ${esState.hint}` : '';
  if (!esState.rows.length) {
    box.innerHTML = esState.keyword
      ? empty('没有结果', '换个关键词试试，或确认 Everything 通道是否已启用')
      : empty('输入关键词开始检索', '例如：进击的巨人 / Sono Bisque / .mkv');
    return;
  }
  box.innerHTML = esState.rows.slice(0, 200).map(r => `<div class="item">
    <div class="thumb">▶</div>
    <div class="body"><div class="name">${esc(r.filename)}</div>
      <div class="meta mono">${esc(r.path)}</div>
      <div class="meta">${r.in_library ? '已在媒体库' : '库外文件'}${r.title_cn ? ` · ${esc(r.title_cn)}` : ''}</div></div>
    <div class="right"><div class="btn-row">
      ${r.in_library
        ? `<button class="btn btn-primary btn-sm" data-action="play" data-id="${r.file_id}">续播</button>`
        : `<button class="btn btn-primary btn-sm" data-action="play-external" data-path="${esc(r.path)}">播放</button>`}
    </div></div></div>`).join('');
}

// ---- 追剧列表：两栏按书写顺序，支持排序、状态转换、本地文件匹配 ---------
function watchlistRowHtml(r, idx) {
  const open = watchlistState.open.has(r.id);
  const matched = num(r.match_count) > 0;
  const files = open && (r.files || []).length
    ? `<div class="wl-files">${r.files.map(f => `<div class="wl-file">
        <span class="mono" title="${esc(f.path)}">${esc(f.filename)}</span>
        ${f.completed ? '<span class="badge green">已看完</span>' : ''}
        <button class="btn btn-sm" data-action="play" data-id="${f.id}">播放</button>
      </div>`).join('')}${num(r.match_count) > (r.files || []).length
        ? `<div class="hint">还有 ${num(r.match_count) - (r.files || []).length} 个文件，点「媒体库搜索」看全部</div>` : ''}</div>`
    : '';
  return `<div class="wl-row">
    <span class="wl-idx">${idx}</span>
    <div class="wl-main">
      <div class="wl-title">${esc(r.title)}</div>
      <div class="wl-sub"><span class="wl-match ${matched ? '' : 'none'}">${matched ? `本地 ${num(r.match_count)} 个文件` : '未匹配到文件'}</span>
        ${r.search_keyword ? `<span class="mono"> · 搜索词 ${esc(r.search_keyword)}</span>` : ''}</div>
      ${files}
    </div>
    <div class="wl-ops">
      <button class="btn btn-sm btn-icon" data-action="watchlist-top" data-id="${r.id}" title="置顶（移到同栏最上面）">⇈</button>
      <button class="btn btn-sm btn-icon" data-action="watchlist-up" data-id="${r.id}" title="上移">↑</button>
      <button class="btn btn-sm btn-icon" data-action="watchlist-down" data-id="${r.id}" title="下移">↓</button>
      <button class="btn btn-sm" data-action="watchlist-toggle" data-id="${r.id}"
        data-to="${r.downloaded ? 0 : 1}">${r.downloaded ? '移回未下载' : '标记已下载'}</button>
      ${matched ? `<button class="btn btn-sm" data-action="watchlist-files" data-id="${r.id}">${open ? '收起' : '本地文件'}</button>
        <button class="btn btn-sm" data-action="goto" data-view="library"
          data-keyword="${esc(r.search_keyword || r.title)}">媒体库搜索</button>` : ''}
      <button class="btn btn-sm btn-danger btn-icon" data-action="watchlist-remove" data-id="${r.id}" title="从追剧列表移除">×</button>
    </div>
  </div>`;
}

function renderWatchlistRows() {
  const kw = watchlistState.keyword.trim().toLowerCase();
  const items = watchlistState.items.filter(r => !kw || r.title.toLowerCase().includes(kw));
  const boxD = document.getElementById('wlDownloaded');
  const boxP = document.getElementById('wlPending');
  if (!boxD || !boxP) return;
  const d = items.filter(r => r.downloaded === 1);
  const p = items.filter(r => r.downloaded === 0);
  boxD.innerHTML = d.length ? d.map((r, i) => watchlistRowHtml(r, i + 1)).join('')
    : empty('已下载清单为空', '把条目从未下载转过来，或导入一份清单');
  boxP.innerHTML = p.length ? p.map((r, i) => watchlistRowHtml(r, i + 1)).join('')
    : empty('未下载清单为空', '点上方「导入清单」粘贴文本');
  const badge = document.getElementById('wlCount');
  if (badge) badge.textContent = `已下载 ${watchlistState.downloaded} · 未下载 ${watchlistState.pending} · 已匹配本地 ${watchlistState.matched}`;
}

async function loadWatchlist() {
  if (watchlistState.loading) return;
  watchlistState.loading = true;
  try {
    const data = await call('get_watchlist', watchlistState.keyword);
    watchlistState.items = data.items || [];
    watchlistState.downloaded = num(data.downloaded);
    watchlistState.pending = num(data.pending);
    watchlistState.matched = num(data.matched);
    const fp = watchlistFingerprint(data);
    if (!watchlistState.keyword) {
      if (fp === watchlistCache.fp && watchlistCache.data) return;  // 后台刷新结果没变化，不重复重建 DOM
      watchlistCache = { data, at: Date.now(), fp };
    }
    renderWatchlistRows();
  } catch (err) {
    const box = document.getElementById('wlDownloaded');
    if (box) box.innerHTML = empty('追剧列表加载失败', String(err && err.message || err));
  } finally { watchlistState.loading = false; }
}

async function renderWatchlist() {
  setContent(`<div class="card"><div class="section-head"><h3>追剧列表</h3>
      <span class="badge blue" id="wlCount">正在统计…</span></div>
    <p class="hint">按你粘贴的书写顺序展示，↑ / ↓ 逐条调整，⇈ 一下移到同栏最上面；
      「标记已下载 / 移回未下载」只在两栏间移动，不删除、不改顺序。
      扫描到的本地剧集会显示匹配数，可就地展开点播，或带着搜索词跳到媒体库。</p>
    <div class="watched-toolbar">
      <input class="input" id="wlSearch" placeholder="搜索清单…" value="${esc(watchlistState.keyword)}" autocomplete="off">
      <input class="input" id="wlNewTitle" placeholder="新增一条作品名…" autocomplete="off">
      <button class="btn btn-sm" data-action="watchlist-add">新增到未下载</button>
      <button class="btn btn-sm btn-primary" data-action="watchlist-import-open">导入清单</button>
    </div>
    <div id="wlImportPanel" style="display:none;margin-top:10px">
      <p class="hint">粘贴含「已下载：」与「未下载：」两段的文本；先预览再入库，默认跳过已存在的条目。</p>
      <textarea class="input wl-import" id="wlImportText" placeholder="已下载：&#10;作品 A&#10;作品 B&#10;未下载：&#10;作品 C"></textarea>
      <div class="btn-row" style="margin-top:8px">
        <button class="btn btn-sm" data-action="watchlist-preview">预览</button>
        <button class="btn btn-sm btn-primary" data-action="watchlist-import">确认入库（追加）</button>
        <button class="btn btn-sm btn-danger" data-action="watchlist-replace">清空并重建</button>
        <span class="hint" id="wlImportHint"></span>
      </div>
    </div>
    <div class="watchlist-cols" style="margin-top:14px">
      <div class="card"><div class="section-head"><h3>已下载</h3><span class="badge green">本地可播</span></div>
        <div class="wl-scroll list" id="wlDownloaded"></div></div>
      <div class="card"><div class="section-head"><h3>未下载</h3><span class="badge amber">待补</span></div>
        <div class="wl-scroll list" id="wlPending"></div></div>
    </div>
  </div>`);
  // 先画上次全量数据，再后台刷新：重复进入追剧列表不再等 IPC。
  if (!watchlistState.keyword && watchlistCache.data) {
    const data = watchlistCache.data;
    watchlistState.items = data.items || [];
    watchlistState.downloaded = num(data.downloaded);
    watchlistState.pending = num(data.pending);
    watchlistState.matched = num(data.matched);
    renderWatchlistRows();
    // 缓存已经上屏，后台刷新不挡点击；只有数据真变了才由 loadWatchlist 重绘。
    void loadWatchlist();
    return;
  }
  await loadWatchlist();
}

// ---- 后台进程管理：守护启停 + 封面缓存进度（抓取入口不再放剧集墙） -------
// 「Obsidian 积累快照」卡片：只读展示上次积累时间与包，不自动跑导出
function renderSnapshotStatus(snap) {
  const state = document.getElementById('procSnapState');
  if (state) state.textContent = snap.generated_at ? `上次积累 ${snap.generated_at}` : '尚未积累';
  const counts = document.getElementById('procSnapCounts');
  if (counts) {
    const c = snap.counts || {};
    counts.textContent = Object.keys(c).length
      ? `看过 ${num(c.watched_works)} 部 · 未看 ${num(c.unseen_works)} 部 · 图片 ${num(c.images)} 张 · 包 ${num(snap.total)} 个`
      : '—';
  }
  const latest = document.getElementById('procSnapLatest');
  if (latest) latest.textContent = snap.latest
    ? `${snap.latest.name}（${(num(snap.latest.size) / 1048576).toFixed(1)} MB · ${snap.latest.saved_at}）` : '—';
  const notes = document.getElementById('procSnapNotes');
  if (notes) notes.textContent = snap.notes || '—';
}

function renderProcessStatus() {
  const d = procState.daemon || {}, c = procState.covers || {}, snap = procState.snapshot || {};
  renderSnapshotStatus(snap);
  const state = document.getElementById('procDaemonState');
  if (state) state.innerHTML = d.running
    ? `<span class="dot"></span> 运行中 · PID ${esc(d.pid || '')}`
    : '<span class="dot gray"></span> 未启动';
  const auto = document.getElementById('procDaemonAuto');
  if (auto) auto.textContent = d.auto_start ? '开启（随软件自动启动）' : '关闭';
  const btn = document.getElementById('procDaemonToggle');
  if (btn) btn.textContent = d.auto_start ? '关闭自动启动' : '开启自动启动';
  renderCoverStatus();
  const bar = document.getElementById('coverProgress');
  if (bar) {
    bar.style.display = c.running ? '' : 'none';
    bar.max = Math.max(1, num(c.total)); bar.value = num(c.done);
  }
  const hits = document.getElementById('procCoverHits');
  if (hits) {
    const h = c.source_hits || {};
    hits.textContent = Object.keys(h).length
      ? Object.entries(h).map(([k, v]) => `${k} ${v} 张`).join(' · ')
      : '尚无新增缓存';
  }
  const dir = document.getElementById('procCoverDir');
  if (dir) dir.textContent = procState.cover_dir || '';
  const cur = document.getElementById('procCoverCurrent');
  if (cur) cur.textContent = c.running
    ? `当前：${c.current || '准备中…'}${c.last_query ? ` · 关键词「${c.last_query}」` : ''}${c.last_hit ? ` · 命中「${c.last_hit}」` : ''}`
    : (c.last_query ? `上次关键词「${c.last_query}」` : '');
  const fail = document.getElementById('procCoverFails');
  if (fail) {
    const rows = c.recent_failures || [];
    fail.innerHTML = rows.length
      ? rows.map(f => `<div>${esc(f.title)} — ${esc(f.error)}${f.query ? `（关键词 ${esc(f.query)}）` : ''}</div>`).join('')
      : '<div>暂无失败记录</div>';
  }
  const startBtn = document.getElementById('procCoverStart');
  if (startBtn) startBtn.disabled = !!c.running;
  const cancelBtn = document.getElementById('procCoverCancel');
  if (cancelBtn) cancelBtn.disabled = !c.running;
  renderRemoteStatus();
}

// iPhone PWA 远程服务卡片状态（与守护一样由 process_status 每 2 秒轮询刷新）
function renderRemoteStatus() {
  const r = procState.remote || {};
  const state = document.getElementById('procRemoteState');
  if (state) {
    state.innerHTML = r.running
      ? `<span class="dot"></span> 运行中 · PID ${esc(r.pid || '')}${r.listening ? ' · 端口已监听' : ''}`
      : '<span class="dot gray"></span> 未启动';
  }
  const addr = document.getElementById('procRemoteAddr');
  if (addr) {
    if (r.running && r.listening) {
      const wildcard = !r.bind || r.bind === '0.0.0.0' || r.bind === '::';
      let host = wildcard ? (location.hostname || '127.0.0.1') : r.bind;
      // 绑通配 :: 时本机访问用 ::1，比 [::] 更直观（与后端启动日志一致）
      if (wildcard && host === '::') host = '::1';
      // IPv6 地址里的冒号会被当成端口分隔符，URL 里必须用方括号包住
      const urlHost = String(host).includes(':') && !String(host).startsWith('[')
        ? `[${host}]` : host;
      addr.textContent = `http://${urlHost}:${r.port}/?token=在手机端输入`;
    } else {
      addr.textContent = r.token_set ? '启动后显示访问地址' : '请先设置访问口令';
    }
  }
  const tokenHint = document.getElementById('procRemoteTokenHint');
  if (tokenHint) tokenHint.textContent = r.token_set ? '已设置（******** 表示保留原值）' : '未设置';
  const s = document.getElementById('procRemoteStart');
  if (s) s.disabled = !!r.running;
  const x = document.getElementById('procRemoteStop');
  if (x) x.disabled = !r.running;
}

async function loadProcessStatus() {
  try {
    const st = await call('process_status');
    procState = { daemon: st.daemon || {}, covers: st.covers || {},
      cover_dir: st.cover_dir || '', snapshot: st.snapshot || {}, remote: st.remote || {} };
    renderProcessStatus();
  } catch (e) { /* 状态刷新失败保留上一次显示，不打断界面 */ }
}

async function renderProcesses() {
  setContent(`<div class="card"><div class="section-head"><h3>后台进程</h3>
      <span class="badge blue">仅停留本页时刷新</span></div>
    <p class="hint">在这里启停后台记录守护、查看剧集图片缓存任务。抓取只在点按钮时执行一次，
      <b>不是定时任务</b>；关闭本页后任务仍在后台继续，回来即可看到最新进度。</p>
    <div class="proc-grid">
      <div class="card"><div class="section-head"><h3>后台记录守护</h3></div>
        <div class="proc-line"><span class="label">运行状态</span><span class="value" id="procDaemonState">检测中…</span></div>
        <div class="proc-line"><span class="label">自动启动</span><span class="value" id="procDaemonAuto">—</span></div>
        <p class="proc-meta">负责轮询 PotPlayer 并写入观看历史与断点。关闭自动启动会立即停止守护；
          再次开启会立即补拉起，并同步左下角状态圆点。</p>
        <div class="btn-row">
          <button class="btn btn-sm btn-primary" data-action="proc-daemon-start">启动</button>
          <button class="btn btn-sm" data-action="proc-daemon-stop">停止</button>
          <button class="btn btn-sm" data-action="proc-daemon-auto" id="procDaemonToggle">切换自动启动</button>
        </div>
      </div>
      <div class="card"><div class="section-head"><h3>剧集图片缓存</h3></div>
        <div class="proc-line"><span class="label">任务状态</span><span class="value" id="coverStatusText">检测中…</span></div>
        <progress id="coverProgress" class="proc-bar" max="100" value="0" style="display:none"></progress>
        <div class="proc-meta">
          <div id="procCoverCurrent"></div>
          <div>本次各源命中：<span id="procCoverHits">—</span></div>
          <div>缓存目录：<span class="mono" id="procCoverDir">—</span></div>
        </div>
        <div class="btn-row" style="margin-top:10px">
          <button class="btn btn-sm btn-primary" data-action="cover-fetch" id="procCoverStart">开始抓取</button>
          <button class="btn btn-sm" data-action="cover-force">强制重抓</button>
          <button class="btn btn-sm" data-action="cover-cancel" id="procCoverCancel">停止</button>
          <button class="btn btn-sm" data-action="goto" data-view="posters">看剧集墙</button>
        </div>
        <p class="hint" style="margin-top:8px">失败原因（最近 8 条，含实际使用的搜索关键词）</p>
        <div class="proc-fail" id="procCoverFails"></div>
      </div>
      <div class="card"><div class="section-head"><h3>Obsidian 积累快照</h3>
          <span class="badge">手动</span></div>
        <div class="proc-line"><span class="label">上次积累</span><span class="value" id="procSnapState">检测中…</span></div>
        <div class="proc-line"><span class="label">内容</span><span class="value" id="procSnapCounts">—</span></div>
        <div class="proc-meta">
          <div>最近快照：<span class="mono" id="procSnapLatest">—</span></div>
          <div>笔记目录：<span class="mono" id="procSnapNotes">—</span></div>
        </div>
        <div class="btn-row" style="margin-top:10px">
          <button class="btn btn-sm btn-primary" data-action="snapshot-export" id="procSnapExport">立即重新积累</button>
          <button class="btn btn-sm" data-action="snapshot-open">打开积累目录</button>
          <button class="btn btn-sm" data-action="goto" data-view="watched">去看过清单</button>
        </div>
        <div class="hint" id="procSnapResult" style="margin-top:8px"></div>
        <p class="hint" style="margin-top:8px">点一次就重新导出「看过 / 未看过」两份清单 + 全部封面到 Obsidian，
          并生成带时间戳的 tar.gz 快照。已写的批注会保留，<b>不是定时任务</b>；过一段时间想更新就再点一次。</p>
      </div>
      <div class="card"><div class="section-head"><h3>iPhone 远程服务</h3>
          <span class="badge blue">PWA</span></div>
        <div class="proc-line"><span class="label">运行状态</span><span class="value" id="procRemoteState">检测中…</span></div>
        <div class="proc-line"><span class="label">访问地址</span><span class="value mono" id="procRemoteAddr">—</span></div>
        <div class="proc-line"><span class="label">访问口令</span><span class="value" id="procRemoteTokenHint">—</span></div>
          <div class="field" style="margin-top:10px"><label>端口 / 绑定地址</label>
          <div class="field-inline">
            <input class="input" id="procRemotePort" type="number" min="1" max="65535" placeholder="8766" style="flex:0 0 90px">
            <input class="input" id="procRemoteBind" type="text" placeholder="0.0.0.0 或 ::" style="flex:1 1 0">
          </div>
          <div class="tip">默认 127.0.0.1 仅本机；手机要访问填 0.0.0.0（IPv4 全部网卡）或 ::（IPv6 全部网卡，同时兼容 IPv4）。
            只走 IPv6 可填 ::1（本机）或具体 IPv6 地址。改完先点「保存配置」。</div>
        </div>
        <div class="field"><label>访问口令</label>
          <input class="input" id="procRemoteToken" type="password" placeholder="留空表示不修改" autocomplete="new-password">
          <div class="tip">首次使用必须设置。留空保存会保留原口令；口令不会写进命令行或回传给手机端。</div>
        </div>
        <div class="btn-row" style="margin-top:4px">
          <button class="btn btn-sm" data-action="proc-remote-save" id="procRemoteSave">保存配置</button>
          <button class="btn btn-sm btn-primary" data-action="proc-remote-start" id="procRemoteStart">启动</button>
          <button class="btn btn-sm" data-action="proc-remote-stop" id="procRemoteStop">停止</button>
        </div>
        <p class="hint" style="margin-top:8px">独立进程，不随软件启动。启动后 iPhone Safari 打开访问地址 →
          分享 →「添加到主屏幕」；首次打开需输入上面设的口令。<b>请勿把端口映射到公网</b>，只在同 WiFi 或组网隧道内使用。</p>
      </div>
    </div>
  </div>`);
  // 用设置里的当前值回填端口/绑定（token 只显示占位符，不回填明文）
  try {
    const rs = await call('get_settings');
    const p = document.getElementById('procRemotePort'); if (p && rs.remote_port) p.value = rs.remote_port;
    const b = document.getElementById('procRemoteBind'); if (b && rs.remote_bind) b.value = rs.remote_bind;
    const t = document.getElementById('procRemoteToken'); if (t && rs.remote_token_set) t.placeholder = '已设置，留空保留原值';
  } catch (e) { /* 配置回填失败不影响启停 */ }
  // 手机端（PWA）只能看状态，不能启停电脑上的服务：隐藏配置输入与按钮，避免点了报「不支持」。
  if (window.__MAGIC_PWA_SERVED__) {
    const card = document.getElementById('procRemoteStart');
    if (card) {
      const box = card.closest('.card');
      if (box) {
        box.querySelectorAll('.field, .btn-row').forEach(function (el) { el.style.display = 'none'; });
      }
    }
  }
  await loadProcessStatus();
  procPollStart();
}

const RENDERERS = {
  home: renderHome, continue: renderContinue, history: renderHistory, library: renderLibrary,
  posters: renderPosters, quicksearch: renderQuickSearch, websearch: renderWebSearch,
  stats: renderStats,
  watched: renderWatched,
  watchlist: renderWatchlist, processes: renderProcesses,
  import: renderImport, scan: renderScan, settings: renderSettings,
};

// 标题旁的 PotPlayer 式下拉：只在点小箭头时展开，点菜单项 / 外部 / Esc 收起。
function closeTitleMenu() {
  const menu = document.getElementById('titleMenu');
  if (!menu || menu.hidden) return;
  menu.hidden = true;
  const btn = document.getElementById('titleMenuBtn');
  if (btn) btn.setAttribute('aria-expanded', 'false');
}

async function refresh() {
  if (!apiReady()) return;
  const [title, subtitle] = VIEW_META[currentView];
  document.getElementById('viewTitle').textContent = title;
  document.getElementById('viewSubtitle').textContent = subtitle;
  // 独立面板窗口的原生标题由建窗参数固定（纯中文、不含 "Magic Video"，避免
  // find_main_window / 单实例误伤），HTML title 不要带主窗口名去覆盖它的语义。
  if (!panelMode) document.title = 'Magic Video · ' + title;
  // 看过的列表让卡片吃满可用高度、表格内部滚动；其它视图保持整页滚动
  document.getElementById('content').classList.toggle('content-fill', currentView === 'watched');
  try {
    await RENDERERS[currentView]();
  } catch (err) {
    setContent(`<div class="card">${empty('页面加载失败', String(err && err.message || err))}</div>`);
  }
}

function switchView(view, opts = {}) {
  if (!VIEW_META[view]) return;
  // 设置 / 扫描目录 / 导入列表是独立原生窗口（能拖出边界、与主窗口并行操作）。
  // 主窗口里点这些入口只负责开窗，不切 currentView、不动导航高亮、不打断播放。
  // 所有 data-action="goto"/nav data-view 最终都汇聚到这里，统一处理。
  if (PANEL_VIEWS.includes(view)) {
    if (!panelMode) call('open_panel', view).catch(() => {});
    return;
  }
  const prev = currentView;
  // 「查看分集 / 媒体库搜索」带搜索词过来：把作品名带进媒体库并自动展开命中分组，
  // 否则跳过去面对几千个文件就忘了自己要点哪部。
  if (view === 'library' && typeof opts.keyword === 'string' && opts.keyword.trim()) {
    fileListState.keyword = opts.keyword.trim();
    fileListState.page = 1;
    fileListState.view_mode = 'series';
    fileListState.mode_touched = true;
    treeState.open.clear();
    // 记住来源页：媒体库顶部出「返回剧集墙」，不用再点导航重新找一遍
    viewReturn = (prev && prev !== view && VIEW_META[prev])
      ? { view: prev, label: VIEW_META[prev][0] } : null;
  } else {
    viewReturn = null;
  }
  currentView = view;
  document.querySelectorAll('.nav-item').forEach(b => b.classList.toggle('active', b.dataset.view === view));
  refresh();
}

// 顶栏常驻控制条的显隐：有正在播的条目或 PotPlayer 在运行就显示。
// 内嵌舞台里的控制条只有内嵌成功时可见，独立窗口模式下必须靠这条。
function syncPlayerBar(available) {
  const bar = document.getElementById('playerBar');
  if (!bar) return;
  bar.hidden = !(available || (currentPlaying && currentPlaying.fileId));
}

// ---------- 外置字幕：扫描视频同目录，切换时设为同名后重播（PotPlayer 自动加载） ----------
let subtitleScanKey = '';            // 避免同一视频反复扫描；格式 "id:<fileId>" / "path:<path>"
let subtitleLoading = false;

async function refreshSubtitles(force) {
  if (!apiReady() || !currentPlaying) return;
  const key = currentPlaying.fileId ? `id:${currentPlaying.fileId}` : `path:${currentPlaying.path}`;
  if (!force && key === subtitleScanKey) return;
  subtitleScanKey = key;
  const data = currentPlaying.fileId
    ? await call('find_subtitles', currentPlaying.fileId)
    : await call('find_subtitles', null, currentPlaying.path);
  const sels = ['topPlayerSubtitle', 'playerSubtitle'].map(id => document.getElementById(id)).filter(Boolean);
  if (!data || !data.ok || !(data.subtitles || []).length) {
    sels.forEach(s => { s.innerHTML = ''; s.hidden = true; });
    return;
  }
  const active = data.subtitles.find(x => x.active);
  const opts = ['<option value="__off__">无字幕（关闭）</option>']
    .concat(data.subtitles.map(s => {
      const label = (s.episode != null ? `E${String(s.episode).padStart(2, '0')} · ` : '') + s.name;
      return `<option value="${esc(s.path)}"${s.active ? ' selected' : ''}>${esc(label)}</option>`;
    })).join('');
  sels.forEach(s => { s.innerHTML = opts; s.hidden = false; });
  if (active) sels.forEach(s => { s.value = active.path; });
}

async function changeSubtitle(value) {
  if (!currentPlaying || subtitleLoading) return;
  subtitleLoading = true;
  try {
    let r;
    if (value === '__off__') {
      r = currentPlaying.fileId
        ? await call('clear_subtitle', currentPlaying.fileId)
        : await call('clear_subtitle', null, currentPlaying.path);
    } else {
      r = currentPlaying.fileId
        ? await call('select_subtitle', value, currentPlaying.fileId)
        : await call('select_subtitle', value, null, currentPlaying.path);
    }
    if (!r || !r.ok) { toast((r && r.error) || '字幕设置失败', false); return; }
    toast(value === '__off__' ? '已关闭字幕，正在重新播放…' : '字幕已切换，正在重新播放…', true);
    // 带断点重播：同名 .ass 会被 PotPlayer 自动加载
    if (currentPlaying.fileId) await playSmart('id', currentPlaying.fileId, false);
    else await playSmart('path', currentPlaying.path, false);
    subtitleScanKey = '';             // 字幕文件变了，下次强制重新扫描
    await refreshSubtitles(true);
  } finally {
    subtitleLoading = false;
  }
}

async function updatePlayerChip() {
  if (!apiReady()) return;
  try {
    const st = await call('get_player_status');
    const chip = document.getElementById('playerChip');
    if (!st.available) {
      chip.innerHTML = '<span class="dot gray"></span><span>PotPlayer 未运行</span>';
      syncPlayerBar(false);
      return;
    }
    // 软件重启后 PotPlayer 还在播、但前端没经过 playSmart 时，用状态里的
    // file_id 补上「当前条目」，这样上一集 / 下一集按钮立刻可用。
    if (st.file_id && !(currentPlaying && currentPlaying.fileId)) {
      currentPlaying = {
        fileId: Number(st.file_id), path: null,
        title: st.title_cn || st.media_name || '',
      };
    }
    const label = st.state === 'playing' ? '播放中' : st.state === 'paused' ? '已暂停' : '已停止';
    chip.innerHTML = `<span class="dot ${st.state === 'playing' ? '' : 'amber'}"></span>
      <span><b>${esc(st.title_cn || st.media_name)}</b> · ${label} · ${fmtMs(st.position_ms)} / ${fmtMs(st.duration_ms)}</span>`;
    syncPlayerBar(true);
  } catch (e) { /* 静默 */ }
}

async function updateDaemonState() {
  try {
    const st = await call('daemon_running');
    const running = !!st.running;
    const dot = document.getElementById('daemonDot');
    const text = document.getElementById('daemonText');
    if (running) {
      dot.className = 'dot';
      text.textContent = '后台记录正在运行';
      daemonBootUntil = 0;                       // 已就绪，结束启动宽限期与短轮询
    } else if (!daemonAutoStart) {
      dot.className = 'dot gray';
      text.textContent = '后台记录已关闭 · 设置里可开启';
    } else if (Date.now() < daemonBootUntil) {
      // 守护刚被拉起时进程列表未必立即可见，此处不能草率判定「未启动」
      dot.className = 'dot amber';
      text.textContent = '后台记录启动中…';
    } else {
      dot.className = 'dot gray';
      text.textContent = '后台记录未启动 · 设置里可开启';
    }
    return running;
  } catch (e) {
    document.getElementById('daemonText').textContent = '后台记录状态未知';
    return false;
  }
}

// 启动后的短时间内用 1 秒间隔把「启动中」纠正为「正在运行」，就绪或超时即停。
function watchDaemonBoot() {
  const timer = setInterval(async () => {
    const running = await updateDaemonState();
    if (running || Date.now() >= daemonBootUntil) clearInterval(timer);
  }, 1000);
}

async function handleAction(action, btn) {
  const id = btn.dataset.id;
  switch (action) {
    case 'bt-open-settings': await openBluetoothSettings(); return;
    case 'bt-dismiss': dismissBluetoothAlert(); return;
    case 'settings-tab':
      switchSettingsTab(btn.dataset.tab);
      return;
    case 'close-settings':
      if (panelMode) { closePanelWindow(); return; }
      closeSettingsDialog();
      return;
    case 'close-panel':
      closePanelWindow();
      return;
    case 'goto':
      if (playerStageActive) await stopEmbedded(true);
      switchView(btn.dataset.view, { keyword: btn.dataset.keyword });
      return;
    case 'goto-back': {
      // 先清掉来源再切：否则 switchView 会把它当成一次新的跳转重新记录
      const target = viewReturn && viewReturn.view;
      viewReturn = null;
      if (!target) { toast('没有可返回的页面', false); return; }
      switchView(target);
      return;
    }
    case 'toggle-embed': {
      const r = await call('set_embed_player', !embeddedMode);
      embeddedMode = !!r.enabled;
      refreshEmbedState();
      toast(embeddedMode ? '已开启软件内播放（失败会自动降级）' : '已改为独立窗口播放');
      return;
    }
    case 'embed-resync': {
      const r = await call('embed_sync', hostRect());
      toast(r.ok ? '画面位置已重排' : (r.error || '重排失败'), r.ok);
      return;
    }
    case 'embed-stop': await stopEmbedded(); return;
    case 'dismiss-continue': {
      const r = await call('dismiss_continue_watching', Number(id));
      toast(r.ok ? '已移出「继续观看」（进度与观看记录保留，再次播放会自动回来）'
        : (r.error || '移除失败'), r.ok);
      await refresh();
      return;
    }
    case 'player-play-pause': await playerControl('play_pause'); return;
    case 'player-stop': await playerControl('stop'); return;
    case 'player-prev': await playerAdjacent('prev'); return;
    case 'player-next': await playerAdjacent('next'); return;
    case 'player-fast-forward': await playerFastForward(); return;
    case 'player-fullscreen': toggleStageZoom(); return;
    case 'toggle-theme': {
      const next = currentTheme === 'dark' ? 'light' : 'dark';
      applyTheme(next);                       // 先本地生效，不等后端往返
      try { await call('set_theme', next); } catch (e) { toast('主题已切换，但未能保存', false); }
      return;
    }
    case 'play': case 'play-start':
      await playSmart('id', id, action === 'play-start');
      return;
    case 'edit-watched': {
      watchedEditing = Number(id);
      watchedEditField = 'title';
      renderWatchedRows();
      const el = document.getElementById('watchedEditTitle');
      if (el) { el.focus(); el.select(); }
      return;
    }
    case 'cancel-watched': watchedEditing = 0; watchedEditField = 'title'; renderWatchedRows(); return;
    case 'save-watched': await saveWatchedEdit(Number(id)); return;
    case 'sync-watched-history': {
      const r = await call('sync_watched_from_history');
      const extra = [];
      if (r.updated) extra.push(`扩展 ${r.updated} 条区间`);
      if (r.merged) extra.push(`合并 ${r.merged} 条旧重复`);
      toast(`已回补 ${r.added} 部作品 · 跳过 ${r.skipped} 条${extra.length ? ' · ' + extra.join(' · ') : ''}`
        + `（扫描 ${r.scanned} 条播放记录）`, r.ok);
      await renderWatched();
      return;
    }
    case 'clean-watched': {
      const preview = await call('clean_watched_list', true);
      if (!preview.updated && !preview.deleted) { toast('没有需要清洗的脏数据'); return; }
      const r = await call('clean_watched_list', false);
      toast(`已清洗 ${r.updated} 条标题 · 删除 ${r.deleted} 条垃圾行`, r.ok);
      await renderWatched();
      return;
    }
    case 'open-watched-folder': {
      const r = await call('open_watched_folder', Number(id));
      toast(r.ok ? '已在文件资源管理器中打开对应文件夹' : (r.error || '打开失败'), r.ok);
      return;                                  // 只开窗口，不整页刷新
    }
    case 'watched-view-mode': {
      watchedViewMode = watchedViewMode === 'cards' ? 'table' : 'cards';
      await renderWatched();
      return;
    }
    case 'watched-group-mode': {
      watchedGrouped = !watchedGrouped;
      await renderWatched();
      return;
    }
    case 'watched-group-toggle': {
      const key = btn.dataset.key;
      if (watchedOpen.has(key)) watchedOpen.delete(key); else watchedOpen.add(key);
      renderWatchedRows();
      return;
    }
    case 'watched-clear-search': {
      watchedKeyword = '';
      watchedEditing = 0;
      const el = document.getElementById('watchedSearch');
      if (el) { el.value = ''; el.focus(); }
      renderWatchedRows();
      return;
    }
    case 'delete-watched': {
      const rid = Number(id);
      await call('delete_watched', rid);
      if (!document.getElementById('watchedListBody')) { await refresh(); toast('已删除'); return; }
      watchedRows = watchedRows.filter(r => Number(r.id) !== rid);
      if (watchedEditing === rid) watchedEditing = 0;
      renderWatchedRows();
      toast('已删除');
      return;
    }
    case 'delete-history': {
      const sid = Number(id);
      const name = btn.dataset.name || '这条观看会话';
      const ok = await confirmDialog({
        title: '删除这一条观看记录',
        message: `将删除「${name}」的这一条观看会话。本地文件、播放进度、断点与看过的列表都会保留。`,
        note: '只删这一条会话记录，删除后不可恢复；软件不会自动删除任何观看记录。',
        items: [],
        confirmText: '删除这条记录',
      });
      if (!ok) return;
      const r = await call('delete_history_session', sid);
      if (!r.ok) { toast(r.error || '删除失败', false); return; }
      toast('已删除该条观看记录 · 文件与进度均保留');
      await refresh();
      return;
    }
    case 'delete-local-file': {
      await confirmAndDeleteLocalFiles([Number(id)], '');
      return;
    }
    case 'delete-series-files': {
      await confirmAndDeleteLocalFiles([], btn.dataset.node || '');
      return;
    }
    case 'mark-watched': {
      const r = await call('mark_watched', Number(id));
      toast(r.ok ? '已标记为看完' : r.error, r.ok);
      break;
    }
    case 'mark-unwatched': {
      const r = await call('mark_unwatched', Number(id));
      toast(r.ok ? '已恢复为未看，可继续观看' : r.error, r.ok);
      break;
    }
    case 'reset-progress': {
      const r = await call('reset_progress', Number(id));
      toast(r.ok ? '进度已重置，历史记录保留' : r.error, r.ok);
      break;
    }
    case 'remove-dir': await call('remove_directory', Number(id)); toast('目录已移除'); break;
    case 'toggle-dir': await call('set_directory_enabled', Number(id), btn.dataset.enabled !== '1'); toast('已更新'); break;
    case 'choose-dir': {
      const r = await call('choose_directory');
      if (r.ok) document.getElementById('dirPath').value = r.path;
      else toast(r.error, false);
      return;
    }
    case 'add-dir': {
      const path = document.getElementById('dirPath').value.trim();
      if (!path) { toast('请先填写目录路径', false); return; }
      const r = await call('add_directory', path);
      toast(r.ok ? '目录已添加，正在后台扫描并匹配中文名' : r.error, r.ok);
      setTimeout(() => { if (currentView === 'scan') refresh(); }, 3000);
      return;
    }
    case 'scan': {
      await call('scan_now'); toast('扫描已在后台开始，完成后自动刷新下面的文件列表');
      setTimeout(() => { if (currentView === 'scan') refresh(); }, 3000);
      return;
    }
    case 'file-refresh': await loadFileList(); toast('列表已刷新'); return;
    case 'rename-work': {
      const gid = btn.dataset.node || '';
      const old = btn.dataset.name || '这部作品';
      const label = await promptDialog({
        title: '修改作品名称',
        message: `给「${old}」换个显示名；留空则恢复自动识别的名称。`,
        value: old, confirmText: '保存名称',
      });
      if (label === null) return;                  // 取消 / Esc
      const r = await call('rename_work', gid, label);
      if (!r.ok) { toast(r.error || '改名失败', false); return; }
      toast(label ? '名称已更新，媒体库 / 剧集墙 / 按新名搜索同步生效' : '已恢复自动识别的名称');
      if (currentView === 'library' || currentView === 'scan') await loadFileList();
      else if (currentView === 'posters') await loadPosterWall();
      else await refresh();
      return;
    }
    case 'rename-watched-group': {
      // 看过的列表卡片墙是「一部作品一张卡」：组内可能有多季 / 多条记录。
      // 只改第一条会让这张卡拆成两张（新旧名字各一张），所以整组一起改。
      const old = btn.dataset.key || '';
      const ids = String(btn.dataset.ids || '').split(',')
        .map(v => Number(v)).filter(v => Number.isFinite(v) && v > 0);
      if (!ids.length) { toast('没有可改名的记录', false); return; }
      const label = await promptDialog({
        title: '修改作品名称',
        message: ids.length > 1
          ? `给「${old}」换个显示名；同一作品的 ${ids.length} 条记录会一起改。`
          : `给「${old}」换个显示名。`,
        value: old, confirmText: '保存名称',
      });
      if (label === null) return;                  // 取消 / Esc
      const name = String(label).trim();
      if (!name) { toast('作品名不能为空', false); return; }
      if (name === old) return;
      let ok = 0;
      let err = '';
      // 剧集墙「看过 · 本地暂无文件」的合成卡按 title_cn 展示，仅改 title 名字不会变；
      // 这类卡片带 data-sync-cn="1"，中英文名一起改。
      const syncCn = btn.dataset.syncCn === '1' ? name : null;
      for (const id of ids) {
        const r = await call('update_watched', id, name, syncCn);
        if (r && r.ok) ok += 1;
        else err = (r && r.error) || '改名失败';
      }
      if (!ok) { toast(err || '改名失败', false); return; }
      toast(ok > 1 ? `已改名 ${ok} 条记录` : '名称已更新');
      // 从哪来回哪去：剧集墙重载墙（合成卡的展示名由后端算），看过的列表只重绘列表。
      if (currentView === 'posters') await loadPosterWall();
      else await renderWatched();
      return;
    }
    case 'set-cover': {
      const name = btn.dataset.name || '';
      if (!name) return;
      // 剧集墙 / 媒体库封面墙 / 看过的列表卡片墙共用同一套卡片 DOM：都走「只刷新这一张」
      // 的局部刷新，不整墙重载、不重拉其余封面。看过的列表的表格视图没有封面图，
      // 局部刷新只会更新缓存（切到卡片墙即是新图），比整页 renderWatched() 轻得多。
      const onCardWall = currentView === 'posters' || currentView === 'watched'
        || ((currentView === 'library' || currentView === 'scan') && fileListState.view_mode === 'cards');
      const picked = await coverDialog({ title: name });
      if (picked && picked.clear) {
        if (onCardWall) await refreshPosterCoverCard(name);
        return;
      }
      if (!picked) return;                       // 取消 / Esc
      const r = await call('set_cover', name, picked.data, picked.srcType);
      if (!r.ok) { toast(r.error || '设定封面失败', false); return; }
      toast('封面已更新，之后自动抓取不会再覆盖它');
      // 只刷新这一张卡：其它编辑（改名/评分/筛选）不受打断。
      if (onCardWall) await refreshPosterCoverCard(name);
      else await refresh();
      return;
    }
    case 'tree-toggle': {
      const key = btn.dataset.node;
      if (!key) return;
      if (treeState.open.has(key)) treeState.open.delete(key);
      else treeState.open.add(key);
      renderTree();
      return;
    }
    case 'tree-expand-all': {
      if (!treeState.data) return;
      // 只展开第一层分组，季 / 子目录仍按需点开，避免一次渲染上千行文件
      treeState.data.groups.forEach(g => treeState.open.add(g.id));
      renderTree();
      return;
    }
    case 'tree-collapse-all': treeState.open.clear(); renderTree(); return;
    case 'file-edit-mode': {
      fileListState.editMode = btn.dataset.edit === '1';
      syncFileEditModeButtons();
      // 只重绘缓存：不重新查库、不重拉封面，切换是即时的
      if (!repaintFileList()) await loadFileList();
      return;
    }
    case 'file-flat': {
      fileViewModeHandler('flat');
      const sel = document.getElementById('fileViewMode');
      if (sel) sel.value = 'flat';
      await loadFileList();
      return;
    }
    case 'file-prev':
      fileListState.page = Math.max(1, fileListState.page - 1);
      await loadFileList(); return;
    case 'file-next':
      fileListState.page += 1;
      await loadFileList(); return;
    case 'file-jump': {
      const jump = Number((document.getElementById('filePageJump') || {}).value || 1);
      fileListState.page = Math.max(1, Math.floor(jump || 1));
      await loadFileList(); return;
    }
    case 'file-all':
      fileListState.page_size = 0;
      fileListState.page = 1;
      { const sel = document.getElementById('filePageSize'); if (sel) sel.value = '0'; }
      toast('正在载入全部文件，数量较多时请稍候', true);
      await loadFileList(); return;
    case 'file-paged':
      fileListState.page_size = 200;
      fileListState.page = 1;
      { const sel = document.getElementById('filePageSize'); if (sel) sel.value = '200'; }
      await loadFileList(); return;
    case 'preview': {
      const text = document.getElementById('importText').value;
      btn.disabled = true; btn.textContent = '正在匹配中文名…';
      try {
        renderPreview(await call('preview_import', text));
      } finally {
        btn.disabled = false; btn.textContent = '解析预览并匹配中文名';
      }
      return;
    }
    case 'choose-import-file': {
      const r = await call('choose_import_file');
      if (r.ok) {
        const el = document.getElementById('listImportPath');
        if (el) el.value = r.path;
      } else if (r.error && r.error !== '已取消') {
        toast(r.error, false);
      }
      return;
    }
    case 'preview-list': {
      const p = ((document.getElementById('listImportPath') || {}).value || '').trim();
      if (!p) { toast('请先填写清单文件路径', false); return; }
      btn.disabled = true; btn.textContent = '正在解析…';
      try {
        const file = await call('read_import_file', p);
        if (!file.ok) { toast(file.error || '读取失败', false); return; }
        const data = await call('preview_import_file', file.filename, file.content);
        if (!data.ok) { toast(data.error || '解析失败', false); return; }
        renderPreview(data);
        toast(`已解析 ${file.filename}（${data.format_label || data.format}）：${data.total} 条清单记录`, true);
      } finally {
        btn.disabled = false; btn.textContent = '解析清单并对比';
      }
      return;
    }
    case 'commit-list': {
      if (!lastPreviewRows.length) { toast('请先点「解析清单并对比」', false); return; }
      // 手改的中文名与「暂不导入」勾选的处理方式与纯文本导入完全一致
      document.querySelectorAll('.cn-edit').forEach(el => {
        const i = Number(el.dataset.idx);
        if (!lastPreviewRows[i]) return;
        const value = el.value.trim();
        if (value !== lastPreviewRows[i].title_cn) {
          lastPreviewRows[i].cn_edited = true;
          lastPreviewRows[i].title_cn = value || lastPreviewRows[i].title;
        }
      });
      const skippedIdx = new Set(
        Array.from(document.querySelectorAll('.skip-row:checked')).map(el => Number(el.dataset.idx)));
      const payload = lastPreviewRows.filter((_, i) => !skippedIdx.has(i));
      const r = await call('commit_import_list', payload);
      toast(`合并完成：新增 ${r.inserted} · 补进度 ${r.updated} · 跳过 ${r.skipped}` +
        (r.pending ? ` · 待确认 ${r.pending}` : '') +
        (r.learned ? ` · 已记住 ${r.learned} 条中文名` : ''), r.ok);
      lastPreviewRows = [];
      document.getElementById('previewBox').innerHTML = empty('合并完成', '到「看过的列表」查看结果');
      return;
    }
    case 'commit': {
      if (!lastPreviewRows.length) { toast('请先点击「解析预览并匹配中文名」', false); return; }
      document.querySelectorAll('.cn-edit').forEach(el => {
        const i = Number(el.dataset.idx);
        if (!lastPreviewRows[i]) return;
        const value = el.value.trim();
        if (value !== lastPreviewRows[i].title_cn) {
          lastPreviewRows[i].cn_edited = true;
          lastPreviewRows[i].title_cn = value || lastPreviewRows[i].title;
        }
      });
      // 「待确认区」里勾了「暂不导入」的行本次跳过
      const skippedIdx = new Set(
        Array.from(document.querySelectorAll('.skip-row:checked')).map(el => Number(el.dataset.idx)));
      const payload = lastPreviewRows.filter((_, i) => !skippedIdx.has(i));
      const r = await call('commit_import', payload);
      toast(`导入 ${r.inserted} 条 · 跳过重复 ${r.skipped} 条` +
        (r.pending ? ` · 待确认 ${r.pending} 条` : '') +
        (r.learned ? ` · 已记住 ${r.learned} 条中文名` : ''), r.ok);
      lastPreviewRows = [];
      document.getElementById('previewBox').innerHTML = empty('导入完成', '到「看过的列表」查看结果');
      return;
    }
    case 'save-settings': {
      const keys = ['potplayer_path', 'poll_interval_sec', 'bluetooth_speaker_name', 'complete_percent',
        'min_resume_percent', 'ignore_seconds_at_start', 'ignore_percent_at_end', 'http_proxy',
        'metadata_source', 'bangumi_base', 'window_width', 'window_height', 'poster_columns',
        'title_lang_pref',
        // 刮削限速与缓存（v0.1.6）：负缓存按小时输入，保存时换算成秒
        'bangumi_rate_ms', 'bangumi_backoff_sec', 'online_cache_ttl_days',
        'obsidian_vault', 'obsidian_folder', 'everything_es_path', 'everything_http_url',
        'everything_http_user', 'everything_http_pass', 'everything_app_path',
        'video_blacklist', 'video_blacklist_paths',
        'pot_key_play_pause', 'pot_key_stop', 'pot_key_faster', 'pot_key_slower',
        'pot_key_reset_speed', 'pot_key_fullscreen', 'pot_speed_step'];
      const data = {};
      keys.forEach(k => { const el = document.getElementById('set-' + k); if (el) data[k] = el.value; });
      const negEl = document.getElementById('set-online_negative_ttl_sec');
      if (negEl) data.online_negative_ttl_sec = String(Math.max(1, Number(negEl.value) || 6) * 3600);
      // 所有开关（含 daemon_auto_start / autostart / embed_player）由 data-setting 统一收集
      document.querySelectorAll('[data-setting]').forEach(el => { data[el.dataset.setting] = el.dataset.value; });
      const r = await call('save_settings', data);
      if (r && r.settings_error) {
        // 写入失败时保留用户刚输入的值，绝不重开浮层读回旧路径（看起来像「保存后又变回去了」）
        toast('设置未保存：' + r.settings_error, false);
        return;
      }
      // 列数即时生效：保存回包里带最新值，先按它重排，不必等下一次 refresh
      if (r && r.poster_columns !== undefined) applyPosterColumns(r.poster_columns);
      if (panelMode) {
        // 独立设置窗口：浮层就是本窗口的全部内容，保存后重开（重新读回最新值），
        // 绝不 closeSettingsDialog——那会把本窗口唯一的内容藏起来变成空白。
        await openSettingsDialog();
      } else {
        await refreshEmbedState();
        closeSettingsDialog();
        // 保存后立刻按新设置重绘当前页：黑名单、标题偏好等改完马上能看到效果，
        // 不用像旧版那样切一次页面才生效。
        await refresh();
      }
      toast('设置已保存');
      return;
    }
    case 'history-batch': {
      const ids = [...document.querySelectorAll('.history-pick:checked')]
        .map(c => Number(c.dataset.fileId)).filter(Boolean);
      if (!ids.length) { toast('请先勾选要处理的条目', false); return; }
      const mode = btn.dataset.mode || 'watched';
      const label = { watched: '标记已看', unwatched: '标记未看', reset: '重置进度' }[mode] || mode;
      if (!confirm(`确定对选中的 ${ids.length} 项执行「${label}」？只改进度，不会删除观看记录。`)) return;
      btn.disabled = true;
      try {
        const r = await call('batch_mark', ids, mode);
        if (r.ok) {
          toast(`已处理 ${num(r.updated)} 项${r.failed ? '，失败 ' + r.failed + ' 项' : ''}`);
          await renderHistory();
        } else {
          toast(r.error || '批量操作失败', false);
        }
      } finally { btn.disabled = false; }
      return;
    }
    case 'diagnose-library': {
      btn.disabled = true; btn.textContent = '检查中…';
      try { renderDiagnose(await call('diagnose_library')); }
      finally { btn.disabled = false; btn.textContent = '检查媒体库'; }
      break;
    }
    case 'preview-relocate': {
      const oldP = ((document.getElementById('relocOld') || {}).value || '').trim();
      const newP = ((document.getElementById('relocNew') || {}).value || '').trim();
      const p = await call('preview_relocate', oldP, newP);
      if (!p.ok) { toast(p.error || '预览失败', false); break; }
      document.getElementById('relocPreview').innerHTML = `<div class="notice">
        将影响 <b>${num(p.affected)}</b> 个文件 · 路径已就绪可立即恢复 <b>${num(p.restorable)}</b> 个 ·
        冲突跳过 ${num(p.conflicts)} 个 · 新路径${p.new_prefix_exists ? '存在' : '<b>当前不存在</b>（可能还没插盘，仍可先改路径）'}
        <br><span class="hint">只改数据库里的路径与缺失标记，不移动/删除任何本地文件，播放进度与历史不受影响。</span></div>
        ${p.affected ? `<div class="btn-row"><button class="btn btn-primary"
          data-action="apply-relocate" data-old="${esc(p.old_prefix)}" data-new="${esc(p.new_prefix)}">确认执行重定位</button></div>`
          : '<p class="hint">没有匹配到任何文件，检查前缀是否写错（要写完整目录，不含末尾斜杠也可以）。</p>'}`;
      break;
    }
    case 'apply-relocate': {
      btn.disabled = true; btn.textContent = '正在重定位…';
      try {
        const r = await call('apply_relocate', btn.dataset.old, btn.dataset.new);
        toast(r.ok
          ? `已重定位 ${r.moved} 个文件${r.conflicts ? `，${r.conflicts} 个冲突留给扫描处理` : ''}`
          : (r.error || '重定位失败'), r.ok);
        if (r.ok) renderDiagnose(await call('diagnose_library'));
      } finally { btn.disabled = false; btn.textContent = '确认执行重定位'; }
      break;
    }
    case 'dismiss-missing': {
      if (!lastMissingIds.length) { toast('没有可隐藏的缺失文件', false); break; }
      if (!confirm(`将隐藏 ${lastMissingIds.length} 个缺失文件的记录（软删，可恢复）。\n`
        + '播放进度与观看历史不会被删除；硬盘插回后扫描到文件会自动恢复。继续？')) break;
      const r = await call('dismiss_missing', lastMissingIds);
      toast(r.ok ? `已隐藏 ${r.dismissed} 个缺失文件` : (r.error || '操作失败'), r.ok);
      if (r.ok) renderDiagnose(await call('diagnose_library'));
      break;
    }
    case 'save-episode': {
      const id = btn.dataset.id;
      const se = document.getElementById('ep-se-' + id);
      const ep = document.getElementById('ep-epi-' + id);
      const r = await call('set_episode', Number(id),
        se ? se.value.trim() : '', ep ? ep.value.trim() : '');
      if (!r.ok) { toast(r.error || '保存失败', false); return; }
      toast('已记下：第 ' + (r.season_no ?? '-') + ' 季 第 ' + (r.episode_no ?? '-') + ' 集');
      renderScan();
      return;
    }
    case 'export-csv': {
      const kind = btn.dataset.kind || 'history';
      btn.disabled = true;
      try {
        const r = await call('export_table', kind);
        const info = document.getElementById('exportInfo');
        if (r.ok) {
          if (info) info.innerHTML = `已导出 ${num(r.rows)} 行 → <span class="mono">${esc(r.path)}</span>`;
          toast('已导出：' + r.path);
        } else {
          toast('导出失败：' + (r.error || '未知错误'), false);
        }
      } finally { btn.disabled = false; }
      return;
    }
    case 'export-nfo': {
      btn.disabled = true;
      try {
        const r = await call('export_nfo');
        const info = document.getElementById('exportInfo');
        if (r.ok) {
          if (info) info.innerHTML = `已导出 ${num(r.works)} 部作品 → <span class="mono">${esc(r.path)}</span>`;
          toast(`已导出 ${num(r.works)} 部作品的 NFO`);
        } else {
          toast('导出失败：' + (r.error || '未知错误'), false);
        }
      } finally { btn.disabled = false; }
      return;
    }
    case 'open-export-folder': {
      const r = await call('open_export_folder');
      if (!r.ok) toast('打开目录失败：' + (r.error || '未知错误'), false);
      return;
    }
    case 'backup-export': {
      btn.disabled = true; btn.textContent = '正在导出…';
      try {
        const r = await call('export_backup');
        const info = document.getElementById('backupInfo');
        if (r.ok) {
          if (info) info.innerHTML = `已导出 ${num(r.total)} 行 → <span class="mono">${esc(r.path)}</span>`;
          toast('备份已导出：' + r.path);
        } else {
          toast('导出失败：' + (r.error || '未知错误'), false);
        }
      } finally { btn.disabled = false; btn.textContent = '导出备份'; }
      return;
    }
    case 'backup-list': {
      const list = await call('list_backups');
      const info = document.getElementById('backupInfo');
      if (info) {
        info.innerHTML = list.length
          ? '已有备份：' + list.slice(0, 8).map(b =>
              `<br>· <span class="mono">${esc(b.name)}</span>（${Math.round(b.size / 1024)} KB · ${esc(b.mtime)}）`).join('')
          : '还没有备份文件。';
      }
      return;
    }
    case 'backup-restore-merge':
    case 'backup-restore-overwrite': {
      const input = document.getElementById('backupPath');
      const path = ((input && input.value) || '').trim();
      if (!path) { toast('请先填写备份 JSON 的完整路径', false); return; }
      const overwrite = action === 'backup-restore-overwrite';
      if (overwrite && !confirm('「覆盖」会用备份整库替换当前数据（恢复前仍会自动备份当前库）。继续？')) return;
      btn.disabled = true; btn.textContent = '正在恢复…';
      try {
        const r = await call('import_backup', path, overwrite ? 'overwrite' : 'merge');
        if (r.ok) {
          const total = Object.values(r.inserted || {}).reduce((a, b) => a + b, 0);
          toast(`恢复完成（${overwrite ? '覆盖' : '仅新增'}）：写入 ${num(total)} 行` +
            (r.auto_backup ? '，已自动备份当前库' : ''));
          await renderSettings();
        } else {
          toast('恢复失败：' + (r.error || '未知错误'), false);
        }
      } finally { btn.disabled = false; btn.textContent = overwrite ? '覆盖' : '仅新增'; }
      return;
    }
    case 'rematch':
    case 'rematch-force': {
      const force = action === 'rematch-force';
      if (force && !confirm('强制重新刮削会清空已缓存的在线匹配结果并重新联网查询；手改过的中文名不会被覆盖。继续？')) break;
      btn.disabled = true; btn.textContent = force ? '正在重刮…' : '正在匹配…';
      try {
        const r = await call('rematch_all', force);
        toast(`重新匹配 ${r.matched} / ${r.total} 条（在线 ${r.by_online} 条${force ? '，已清空缓存' : ''}）`, r.ok);
      } finally {
        btn.disabled = false;
      }
      break;
    }
    case 'import-alias-file': {
      const r = await call('import_alias_file');
      toast(r.ok ? `已导入 ${r.imported} 条对照，重新匹配 ${r.rematched} 条` : r.error, r.ok);
      break;
    }
    case 'open-data': await call('open_data_folder'); return;
    case 'stats-range': {
      const days = Number(btn.dataset.days) || 30;
      statsState.days = days;
      document.querySelectorAll('[data-action="stats-range"]').forEach(b => {
        b.classList.toggle('btn-primary', Number(b.dataset.days) === days);
      });
      const badge = document.getElementById('statsRange');
      if (badge) badge.textContent = `近 ${days} 天`;
      await loadStats();
      return;
    }
    case 'stats-refresh': await loadStats(); toast('统计已刷新'); return;
    case 'calendar-shift': {
      const step = Number(btn.dataset.step) || 1;
      const [y, m] = String(statsState.calendar && statsState.calendar.month || '')
        .split('-').map(Number);
      if (!y || !m) return;
      const base = new Date(y, m - 1 + step, 1);
      statsState.month = `${base.getFullYear()}-${String(base.getMonth() + 1).padStart(2, '0')}`;
      statsState.calendar = await call('get_watch_calendar', statsState.month);
      renderCalendarBody();
      return;
    }
    case 'poster-mode': {
      const mode = btn.dataset.mode === 'season' ? 'season' : 'work';
      if (posterState.mode === mode) return;
      posterState.mode = mode;
      document.querySelectorAll('[data-action="poster-mode"]').forEach(b => {
        b.classList.toggle('btn-primary', b.dataset.mode === mode);
      });
      renderPosterCards();
      return;
    }
    case 'poster-edit-mode': {
      posterState.editMode = btn.dataset.edit === '1';
      document.querySelectorAll('[data-action="poster-edit-mode"]').forEach(b => {
        b.classList.toggle('btn-primary', (b.dataset.edit === '1') === posterState.editMode);
      });
      renderPosterCards();
      return;
    }
    case 'rate-work': {
      const key = btn.dataset.node || '';
      const name = btn.dataset.name || '';
      const current = btn.dataset.rating || '';
      const rating = prompt(`给「${name}」打分（0~10，留空表示不打分）：`, current);
      if (rating === null) return;
      const tags = prompt('标签（用逗号分隔，例如：神作, 已追完）：', btn.dataset.tags || '');
      if (tags === null) return;
      const r = await call('save_work_meta', key, rating.trim(), tags);
      if (!r.ok) { toast(r.error || '保存失败', false); return; }
      posterState.metas[key] = r;
      renderPosterCards();
      // 看过的列表：卡片墙与表格共用 watchedMetas，重绘列表即可出现星标（不发请求）
      if (currentView === 'watched') {
        watchedMetas[key] = r;
        renderWatchedRows();
      }
      // 媒体库封面墙用的是同一批卡片：重绘当前缓存，评分角标立刻出现（不发请求）
      if ((currentView === 'library' || currentView === 'scan') && fileListState.view_mode === 'cards') {
        repaintFileList();
      }
      toast('已保存：' + (r.rating ? `${r.rating} 分` : '未打分')
        + (r.tags ? ` · ${r.tags}` : ''));
      return;
    }
    case 'cover-fetch': {
      const r = await call('start_cover_fetch', 0, false);
      toast(r.ok ? `已启动后台抓取（${r.total} 部作品）· 进度在后台进程页可见` : (r.error || '启动失败'), r.ok);
      await loadProcessStatus(); procPollStart();
      return;
    }
    case 'cover-force': {
      const r = await call('start_cover_fetch', 0, true);
      toast(r.ok ? `已启动强制重抓（${r.total} 部作品）` : (r.error || '启动失败'), r.ok);
      await loadProcessStatus(); procPollStart();
      return;
    }
    case 'cover-cancel': {
      await call('cancel_cover_fetch');
      toast('已请求停止，当前这一张完成后即停');
      await loadProcessStatus();
      return;
    }
    case 'snapshot-export': {
      // 手动积累：一次可能要复制 295 张图并打 125 MB 包，期间只禁用这个按钮，
      // 守护启停 / 封面抓取等其它卡片照常可用。
      const exportBtn = document.getElementById('procSnapExport');
      const result = document.getElementById('procSnapResult');
      if (exportBtn) exportBtn.disabled = true;
      if (result) result.textContent = '正在整理清单、复制图片并打包，请稍候…';
      try {
        const r = await call('export_snapshot');
        if (result) result.textContent = r && r.ok
          ? `完成：${r.generated_at} · 看过 ${num(r.watched)} 部 / 未看 ${num(r.unseen)} 部 · 图片 ${num(r.images)} 张 · ${r.package || ''}`
          : `失败：${(r && r.error) || '未知错误'}`;
        toast(r && r.ok ? '积累完成，笔记与快照包已更新' : ((r && r.error) || '积累失败'), !!(r && r.ok));
        await loadProcessStatus();
      } finally {
        if (exportBtn) exportBtn.disabled = false;
      }
      return;
    }
    case 'snapshot-open': {
      const r = await call('open_snapshot_notes');
      if (!r || !r.ok) toast((r && r.error) || '打开积累目录失败', false);
      return;
    }
    case 'proc-daemon-start': {
      const r = await call('start_daemon');
      toast(r.ok ? (r.already ? '守护已在运行' : '已启动后台记录') : (r.error || '启动失败'), !!r.ok);
      await updateDaemonState(); await loadProcessStatus();
      return;
    }
    case 'proc-daemon-stop': {
      const r = await call('stop_daemon');
      toast(r.ok ? `已停止 ${num(r.stopped)} 个守护进程` : (r.error || '停止失败'), !!r.ok);
      await updateDaemonState(); await loadProcessStatus();
      return;
    }
    case 'proc-daemon-auto': {
      const next = !procState.daemon.auto_start;
      await call('save_settings', { daemon_auto_start: next ? 1 : 0 });
      daemonAutoStart = next;
      toast(next ? '已开启自动启动并补拉起守护' : '已关闭自动启动并停止守护');
      await updateDaemonState(); await loadProcessStatus();
      return;
    }
    case 'proc-remote-save': {
      const p = document.getElementById('procRemotePort');
      const b = document.getElementById('procRemoteBind');
      const t = document.getElementById('procRemoteToken');
      const data = {};
      if (p && p.value) data.remote_port = p.value;
      if (b && b.value) data.remote_bind = b.value.trim();
      if (t && t.value) data.remote_token = t.value.trim();
      if (!Object.keys(data).length) { toast('没有需要保存的改动', false); return; }
      const r = await call('save_settings', data);
      toast(r && r.ok ? '远程服务配置已保存' : ((r && r.error) || '保存失败'), !!(r && r.ok));
      if (t) t.value = '';
      await loadProcessStatus();
      return;
    }
    case 'proc-remote-start': {
      const r = await call('start_remote');
      toast(r.ok ? (r.already ? '远程服务已在运行' : '已启动 iPhone 远程服务') : (r.error || '启动失败'), !!r.ok);
      await loadProcessStatus();
      return;
    }
    case 'proc-remote-stop': {
      const r = await call('stop_remote');
      toast(r.ok ? `已停止 ${num(r.stopped)} 个远程服务进程` : (r.error || '停止失败'), !!r.ok);
      await loadProcessStatus();
      return;
    }
    case 'watchlist-import-open': {
      const panel = document.getElementById('wlImportPanel');
      if (panel) panel.style.display = panel.style.display === 'none' ? '' : 'none';
      return;
    }
    case 'watchlist-preview': {
      const text = (document.getElementById('wlImportText') || {}).value || '';
      const r = await call('watchlist_preview', text);
      const hint = document.getElementById('wlImportHint');
      if (hint) hint.textContent = r.ok
        ? `预览：共 ${num(r.total)} 条 · 已下载 ${num(r.downloaded)} · 未下载 ${num(r.pending)}｜前几条：${(r.sample || []).join('、')}`
        : (r.error || '预览失败');
      return;
    }
    case 'watchlist-import': case 'watchlist-replace': {
      const text = (document.getElementById('wlImportText') || {}).value || '';
      const replace = action === 'watchlist-replace';
      const r0 = await call('watchlist_preview', text);
      if (!r0.ok || !num(r0.total)) { toast(r0.error || '没有可导入的条目', false); return; }
      if (replace) {
        const ok = await confirmDialog({
          title: '清空并重建追剧列表',
          message: `将删除现有追剧清单，按新文本重建 ${num(r0.total)} 条（已下载 ${num(r0.downloaded)} / 未下载 ${num(r0.pending)}）。`,
          note: '只影响追剧清单；媒体库、观看历史与看过的列表不受影响。',
          items: [], confirmText: '清空并重建',
        });
        if (!ok) return;
      }
      const r = await call('watchlist_import', text, replace);
      toast(r.ok ? `已入库 ${num(r.added)} 条 · 跳过重复 ${num(r.skipped)} 条（已下载 ${num(r.downloaded)} / 未下载 ${num(r.pending)}）`
        : (r.error || '导入失败'), !!r.ok);
      if (r.ok) await loadWatchlist();
      return;
    }
    case 'watchlist-add': {
      const el = document.getElementById('wlNewTitle');
      const title = (el && el.value || '').trim();
      if (!title) { toast('请先填写作品名', false); return; }
      const r = await call('watchlist_add', title, false);
      toast(r.ok ? '已加入未下载清单' : (r.error || '新增失败'), !!r.ok);
      if (r.ok && el) el.value = '';
      await loadWatchlist();
      return;
    }
    case 'watchlist-top': {
      const r = await call('watchlist_top', Number(id));
      if (!r.ok) { toast(r.error || '置顶失败', false); return; }
      toast(r.already_top ? '已经在最上面了' : '已置顶');
      await loadWatchlist();
      return;
    }
    case 'watchlist-up': case 'watchlist-down': {
      const r = await call('watchlist_move', Number(id), action === 'watchlist-up' ? -1 : 1);
      if (!r.ok) { toast(r.error || '移动失败', false); return; }
      await loadWatchlist();
      return;
    }
    case 'watchlist-toggle': {
      const r = await call('watchlist_set_downloaded', Number(id), btn.dataset.to === '1');
      if (!r.ok) { toast(r.error || '状态修改失败', false); return; }
      toast(r.downloaded ? '已移到「已下载」' : '已移回「未下载」');
      await loadWatchlist();
      return;
    }
    case 'watchlist-files': {
      const rid = Number(id);
      if (watchlistState.open.has(rid)) watchlistState.open.delete(rid);
      else watchlistState.open.add(rid);
      renderWatchlistRows();   // 只重绘行，不重新查库
      return;
    }
    case 'watchlist-remove': {
      const ok = await confirmDialog({
        title: '从追剧列表移除',
        message: '只移除这条追剧记录，本地视频、观看历史与播放进度全部保留。',
        items: [], confirmText: '移除', danger: false,
      });
      if (!ok) return;
      const r = await call('watchlist_remove', Number(id));
      toast(r.ok ? '已移除' : (r.error || '移除失败'), !!r.ok);
      await loadWatchlist();
      return;
    }
    case 'es-search': {
      const kw = (document.getElementById('esSearch') || {}).value || '';
      esState.keyword = kw.trim();
      const r = await call('everything_search', esState.keyword, 200);
      esState.rows = r.rows || [];
      esState.source = r.source || '';
      esState.hint = r.hint || '';
      renderEsResults();
      return;
    }
    case 'everything-open': {
      const r = await call('everything_open');
      toast(r.ok ? '已打开 Everything' : (r.error || '打开失败'), !!r.ok);
      return;
    }
    case 'web-search': {
      const kw = ((document.getElementById('webSearch') || {}).value || '').trim();
      if (!kw) { toast('请输入要搜索的动漫名', false); return; }
      webState.query = kw;
      if (webState.loading) return;
      webState.loading = true;
      btn.disabled = true;
      const label = btn.textContent;
      btn.textContent = '搜索中…';
      try {
        const r = await call('web_search', kw);
        webState.keyword = kw;
        webState.items = r.items || [];
        webState.errors = r.errors || {};
        webState.links = r.links || {};
        renderWebResults();
        if (!webState.items.length) toast(r.error || '两个站点都没有返回结果', false);
      } catch (err) {
        toast(String(err && err.message || err), false);
      } finally {
        btn.disabled = false;
        btn.textContent = label;
        webState.loading = false;
      }
      return;
    }
    case 'web-filter': {
      webState.source = btn.dataset.source || 'all';
      document.querySelectorAll('[data-action="web-filter"]').forEach(b => {
        b.classList.toggle('btn-primary', b.dataset.source === webState.source);
      });
      renderWebResults();
      return;
    }
    case 'web-link': {
      // 站点搜索页：解析结果为空时的兜底出口，直接让用户在浏览器里看原站
      const kw = ((document.getElementById('webSearch') || {}).value || webState.query || '').trim();
      const source = btn.dataset.source || 'agedm';
      const url = (webState.links || {})[source];
      const target = kw
        ? (source === 'agedm'
          ? `https://www.agedm.io/search?query=${encodeURIComponent(kw)}`
          : `https://seeduck.cc/s/${encodeURIComponent(kw)}/`)
        : (url || '');
      if (!target) { toast('先输入关键词', false); return; }
      const r = await call('open_url', target);
      toast(r.ok ? '已在浏览器打开' : (r.error || '打开失败'), !!r.ok);
      return;
    }
    case 'web-open': {
      const r = await call('open_url', btn.dataset.url || '');
      toast(r.ok ? '已在浏览器打开详情页' : (r.error || '打开失败'), !!r.ok);
      return;
    }
    case 'play-external':
      await playSmart('path', btn.dataset.path || '', false);
      return;
    case 'obsidian-sync': {
      btn.disabled = true; btn.textContent = '正在同步…';
      try {
        const r = await call('obsidian_sync');
        if (r.ok) toast(`已同步 ${r.created + r.updated + r.unchanged} 篇笔记 · 路线图 ${r.roadmap_items} 条`, true);
        else toast(r.error || '同步失败', false);
      } finally {
        btn.disabled = false; btn.textContent = '同步到 Obsidian';
      }
      break;
    }
    case 'obsidian-open': {
      const r = await call('obsidian_open_folder');
      if (!r.ok) toast(r.error || '打开失败', false);
      return;
    }
    default: return;
  }
  await refresh();
}

document.addEventListener('click', async (ev) => {
  const menuBtn = ev.target.closest('[data-action="toggle-title-menu"]');
  if (menuBtn) {
    const menu = document.getElementById('titleMenu');
    if (!menu) return;
    const open = menu.hidden;
    menu.hidden = !open;
    menuBtn.setAttribute('aria-expanded', String(open));
    return;
  }
  const nav = ev.target.closest('.nav-item');
  if (nav) {
    closeTitleMenu();
    // 「设置」只是弹窗：不打断内嵌播放，也不切当前页
    if (nav.dataset.view === 'settings') { switchView('settings'); return; }
    if (playerStageActive) await stopEmbedded(true);   // 离开播放页 -> 播放器还原为独立窗口，播放不中断
    switchView(nav.dataset.view);
    return;
  }
  // 点到菜单以外的地方就收起下拉；点菜单内部（分隔线等）不动。
  if (!ev.target.closest('#titleMenu')) closeTitleMenu();
  const sw = ev.target.closest('[data-setting]');
  if (sw) {
    const on = sw.dataset.value !== '1';
    sw.dataset.value = on ? '1' : '0';
    sw.classList.toggle('on', on);
    return;
  }
  const btn = ev.target.closest('[data-action]');
  if (!btn) return;
  try {
    await handleAction(btn.dataset.action, btn);
  } catch (err) {
    toast(String(err && err.message || err), false);
  }
});

// 搜索与筛选只局部刷新列表容器，不重建输入框，因此不会丢焦点或光标
document.addEventListener('input', (ev) => {
  const el = ev.target;
  // 看过的列表：本地即时过滤，零延迟；不重建输入框
  if (el.id === 'watchedSearch') {
    watchedKeyword = el.value;
    watchedEditing = 0;
    renderWatchedRows();
    return;
  }
  if (el.id === 'posterSearch') {
    posterState.keyword = el.value;
    renderPosterCards();   // 已有卡片本地过滤，不发请求
    return;
  }
  if (el.id === 'wlSearch') {
    watchlistState.keyword = el.value;
    renderWatchlistRows();  // 全量已在内存，本地即时过滤
    return;
  }
  if (el.id !== 'fileSearch') return;
  const value = el.value;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    fileListState.keyword = value;
    fileListState.page = 1;
    loadFileList();
  }, 250);
});

// 双击单元格直接编辑：作品名改名 / 第几季改数字；焦点离开整行时自动保存
document.addEventListener('dblclick', (ev) => {
  const td = ev.target.closest('[data-edit-watched]');
  if (!td) return;
  watchedEditing = Number(td.dataset.editWatched);
  watchedEditField = td.dataset.field === 'season_no' ? 'season_no' : 'title';
  renderWatchedRows();
  const el = document.getElementById(watchedEditField === 'season_no' ? 'watchedEditSeason'
    : (td.dataset.field === 'title_cn' ? 'watchedEditCn' : 'watchedEditTitle'));
  if (el) { el.focus(); el.select(); }
});

document.addEventListener('focusout', (ev) => {
  if (!watchedEditing) return;
  if (!['watchedEditTitle', 'watchedEditCn', 'watchedEditSeason'].includes(ev.target.id)) return;
  const rid = watchedEditing;
  setTimeout(() => {
    if (!watchedEditing || watchedEditing !== rid) return;
    const active = document.activeElement;
    // 焦点仍在编辑行内（切到另一个输入框 / 点保存 / 点取消）时不提前保存
    if (active && active.closest && active.closest('.watched-edit')) return;
    saveWatchedEdit(rid);
  }, 0);
});

// 改名行内编辑：Enter 保存、Esc 取消
document.addEventListener('keydown', (ev) => {
  if (ev.key === 'Enter' && ev.target.id === 'esSearch') {
    ev.preventDefault();
    const btn = document.querySelector('[data-action="es-search"]');
    if (btn) btn.click();
    return;
  }
  if (ev.key === 'Enter' && ev.target.id === 'webSearch') {
    ev.preventDefault();
    const btn = document.querySelector('[data-action="web-search"]');
    if (btn) btn.click();
    return;
  }
  if (ev.key === 'Enter' && ev.target.id === 'wlNewTitle') {
    ev.preventDefault();
    const btn = document.querySelector('[data-action="watchlist-add"]');
    if (btn) btn.click();
    return;
  }
  if (!watchedEditing) return;
  const id = ev.target.id;
  if (!['watchedEditTitle', 'watchedEditCn', 'watchedEditSeason'].includes(id)) return;
  if (ev.key === 'Enter') {
    ev.preventDefault();
    const btn = document.querySelector(`[data-action="save-watched"][data-id="${watchedEditing}"]`);
    if (btn) btn.click();
  } else if (ev.key === 'Escape') {
    watchedEditing = 0;
    renderWatchedRows();
  }
});

document.addEventListener('change', (ev) => {
  const el = ev.target;
  if (el.id === 'playerSpeed' || el.id === 'topPlayerSpeed') { setPlayerSpeed(el.value); return; }
  if (el.id === 'playerSubtitle' || el.id === 'topPlayerSubtitle') {
    ['playerSubtitle', 'topPlayerSubtitle'].forEach(id => {
      const other = document.getElementById(id);
      if (other && other !== el) other.value = el.value;
    });
    changeSubtitle(el.value);
    return;
  }
  if (el.id === 'historySelectAll') {
    document.querySelectorAll('.history-pick').forEach(c => { c.checked = el.checked; });
    updateHistoryBatchInfo();
    return;
  }
  if (el.classList && el.classList.contains('history-pick')) { updateHistoryBatchInfo(); return; }
  if (el.classList && el.classList.contains('version-select')) {
    const id = Number(el.value);
    if (id) playSmart('id', id, false);
    return;
  }
  const handlers = {
    fileDir: () => { fileListState.directory_id = Number(el.value) || 0; },
    fileMatch: () => { fileListState.match_state = el.value; },
    fileSort: () => { fileListState.sort = el.value; },
    filePageSize: () => { fileListState.page_size = Number(el.value); },
    fileViewMode: () => fileViewModeHandler(el.value),
  };
  if (handlers[el.id]) {
    handlers[el.id]();
    fileListState.page = 1;
    loadFileList();
    return;
  }
  // 每行数量：CSS 变量即时重排，不重新拉数据；后端只需持久化这一个键
  if (el.id === 'posterCols' || el.id === 'fileCols') {
    const n = Number(el.value) || 0;
    applyPosterColumns(n);
    ['posterCols', 'fileCols'].forEach(id => {
      const other = document.getElementById(id);
      if (other) other.value = String(n);
    });
    call('save_settings', { poster_columns: n }).then(r => {
      if (r && r.settings_error) toast('每行数量保存失败：' + r.settings_error, false);
    }).catch(() => {});
    return;
  }
  // 剧集墙来源 / 状态筛选：后端按 opt 过滤并缓存，需重新拉数据
  if (el.id === 'posterSource') { posterState.source = el.value; loadPosterWall(); return; }
  if (el.id === 'posterMatch') { posterState.match_state = el.value; loadPosterWall(); return; }
});

async function init() {
  if (inited) return;
  inited = true;
  // 独立工具窗口：只渲染自己的视图，不碰守护 / 播放器 / 内嵌舞台（那是主窗口的职责）。
  if (panelMode) {
    setupPanelChrome();
    try {
      const info = await call('get_app_info');
      applyTheme(info.theme);
      applyPosterColumns(info.poster_columns);
    } catch (e) { /* 忽略 */ }
    try {
      if (panelMode === 'settings') {
        // 设置视图写的是 #settingsPane（浮层容器），panel 模式下让该浮层铺满窗口
        await openSettingsDialog();
      } else {
        await refresh();
      }
    } catch (e) { /* 面板刷新失败不阻断窗口 */ }
    return;
  }
  try {
    const info = await call('get_app_info');
    document.getElementById('versionText').textContent = `v${info.version} · 数据仅存本机`;
    applyTheme(info.theme);
    applyPosterColumns(info.poster_columns);
  } catch (e) { /* 忽略 */ }
  // 原生窗口标题栏不受 CSS 控制，窗口就绪后同步一次；重启深色模式也不会退回白条
  try { await call('sync_native_theme'); } catch (e) { /* 不支持 DWM 时静默降级 */ }
  // 后台记录默认自动启动：create_window 已先拉起一次，此处为幂等兜底（不会重复拉起）
  try {
    const boot = await call('ensure_daemon_auto_start');
    daemonAutoStart = !(boot && boot.disabled);
  } catch (e) { /* 守护启动失败不影响界面 */ }
  // 任何一步刷新抛错都不能阻断状态轮询：以前 refresh() 一旦异常，
  // 左下角会永远停在启动那一刻的旧文案，看起来就像「守护没起来」。
  if (daemonAutoStart) daemonBootUntil = Date.now() + 12000;
  try { await refreshEmbedState(); } catch (e) { /* 内嵌播放状态降级不影响界面 */ }
  try { await refresh(); } catch (e) { /* 首页刷新失败不影响状态与轮询注册 */ }
  // 首页可用后立即在后台预热封面缓存，避免第一次点媒体库要等 171 张 data URI。
  setTimeout(() => { void warmCoverCache(); }, 0);
  await updateDaemonState();
  if (daemonAutoStart && daemonBootUntil) watchDaemonBoot();
  try { await updatePlayerChip(); } catch (e) { /* 播放器状态降级不影响界面 */ }
  setInterval(updatePlayerChip, 3000);
  setInterval(updateDaemonState, 8000);
  setInterval(() => { if (currentView === 'home' && !playerStageActive) refresh(); }, 12000);
}

// 切回软件窗口时立即校正守护状态与断点 / 历史，不必等下一轮轮询
window.addEventListener('focus', () => {
  updateDaemonState();
  if ((currentView === 'home' || currentView === 'continue')
      && !watchedEditing && !playerStageActive) refresh();
});

// 窗口缩放 / DPI 变化时把原生播放器重新摆回舞台矩形
window.addEventListener('resize', () => {
  if (!playerStageActive) return;
  clearTimeout(embedResizeTimer);
  embedResizeTimer = setTimeout(() => {
    if (playerStageActive) call('embed_sync', hostRect()).catch(() => {});
  }, 120);
});

// 设置弹窗：Esc 关闭。独立监听（不复用上面的 Enter 分支），任何输入框里按 Esc 都生效。
document.addEventListener('keydown', (ev) => {
  if (ev.key !== 'Escape') return;
  // 独立工具窗口：Esc 关闭自己的窗口（设置面板里 Esc 也先关窗口）
  if (panelMode) { ev.preventDefault(); closePanelWindow(); return; }
  const root = document.getElementById('settingsModal');
  if (root && !root.hidden) { ev.preventDefault(); closeSettingsDialog(); }
  closeTitleMenu();
});

window.addEventListener('pywebviewready', init);
if (apiReady()) init();
