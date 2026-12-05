// 全局状态：替代原 engine.js 的模块级全局变量（currentView / embeddedMode /
// playerStageActive / currentPlaying / daemonAutoStart 等）。
// 各视图组件通过 useApp() 读写，彻底去掉全局可变状态与 DOM 直接操作。
import React, { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { call } from '../bridge/api';
import { fmtMs, invalidateCoverCache } from '../utils/covers';

export const VIEW_META: Record<string, [string, string]> = {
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

export const MATCH_LABEL: Record<string, [string, string]> = {
  builtin: ['离线词典', 'green'], local: ['本地词典', 'green'], online: ['在线匹配', 'green'],
  native: ['中文原名', 'blue'], user: ['手动指定', 'green'], base: ['主标题匹配', 'blue'], none: ['未匹配', 'amber'],
};

export interface Playing { fileId: number | null; path: string | null; title: string; }

export interface ConfirmOpts {
  title: string; message: string; note?: string; items?: string[];
  confirmText?: string; danger?: boolean;
}

export interface Dialogs {
  confirm: (opts: ConfirmOpts) => Promise<boolean>;
  prompt: (opts: { title: string; message: string; value?: string; confirmText?: string }) => Promise<string | null>;
  cover: (opts: { title: string }) => Promise<any>;
}

interface AppCtx {
  view: string;
  setView: (view: string, opts?: { keyword?: string; back?: boolean }) => void;
  viewReturn: string | null;
  goBack: () => void;
  pendingKeyword: string | null;
  clearPendingKeyword: () => void;
  theme: 'light' | 'dark';
  toggleTheme: () => void;
  posterColumns: number;
  setPosterColumns: (n: number, persist?: boolean) => void;
  embeddedMode: boolean;
  setEmbeddedMode: (v: boolean) => void;
  refreshEmbedState: () => Promise<void>;
  stageActive: boolean;
  stageTitle: string;
  openStage: (title?: string) => void;
  closeStage: () => void;
  stageZoom: boolean;
  toggleStageZoom: () => void;
  playing: Playing;
  setPlaying: (p: Playing) => void;
  playerAvailable: boolean;
  setPlayerAvailable: (v: boolean) => void;
  playerStatus: any;
  subtitles: any[];
  setSubtitles: (v: any[]) => void;
  currentSubtitle: string;
  setCurrentSubtitle: (v: string) => void;
  toast: (msg: string, ok?: boolean) => void;
  toasts: { id: number; msg: string; ok: boolean }[];
  dialogs: Dialogs;
  refreshKey: number;
  refresh: () => void;
  panelMode: string;
  pwaServed: boolean;
  refreshDaemon: () => Promise<void>;
  daemonRunning: boolean | null;
  daemonBootUntil: number;
  playId: (id: any, fromStart?: boolean) => Promise<void>;
  playPath: (path: string) => Promise<void>;
  playerControl: (action: string) => Promise<void>;
  playerAdjacent: (dir: 'prev' | 'next') => Promise<void>;
  playerFastForward: () => Promise<void>;
  changeSubtitle: (value: string) => Promise<void>;
  hostRect: () => { x: number; y: number; w: number; h: number; dpr: number };
}

const Ctx = createContext<AppCtx | null>(null);
export function useApp(): AppCtx {
  const v = useContext(Ctx);
  if (!v) throw new Error('useApp must be used within AppProvider');
  return v;
}

function applyTheme(theme: 'light' | 'dark') {
  document.documentElement.setAttribute('data-theme', theme);
}

export function AppProvider({ children }: { children: React.ReactNode }) {
  const urlParams = new URLSearchParams(location.search);
  const panelMode = String(urlParams.get('panel') || '').trim().toLowerCase();
  const PANEL_VIEWS = ['settings', 'scan', 'import'];
  const queryView = String(urlParams.get('view') || '').trim().toLowerCase();
  const initialView = panelMode && PANEL_VIEWS.includes(panelMode) ? panelMode
    : (queryView && VIEW_META[queryView] ? queryView : 'home');
  const pwaServed = !!(window as any).__MAGIC_PWA_SERVED__;

  const [view, setViewState] = useState(initialView);
  const [viewReturn, setViewReturn] = useState<string | null>(null);
  const [pendingKeyword, setPendingKeyword] = useState<string | null>(null);
  const [theme, setTheme] = useState<'light' | 'dark'>(
    document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light');
  const [posterColumns, setPosterColumnsState] = useState(0);
  const [embeddedMode, setEmbeddedMode] = useState(true);
  const [stageActive, setStageActive] = useState(false);
  const [stageTitle, setStageTitle] = useState('正在播放');
  const [stageZoom, setStageZoom] = useState(false);
  const [playing, setPlaying] = useState<Playing>({ fileId: null, path: null, title: '' });
  const [playerAvailable, setPlayerAvailable] = useState(false);
  // 播放器实时状态（position_ms / duration_ms / percent / state / healthy / title_cn）。
  // 由 3 秒轮询 updatePlayerChip 刷新，订阅它的「正在播放」进度条会随之自动更新，
  // 不再只在手动刷新（refreshKey）时才动。
  const [playerStatus, setPlayerStatus] = useState<any>({});
  const [subtitles, setSubtitles] = useState<any[]>([]);
  const [currentSubtitle, setCurrentSubtitle] = useState('');
  const [toasts, setToasts] = useState<{ id: number; msg: string; ok: boolean }[]>([]);
  const [refreshKey, setRefreshKey] = useState(0);
  const [daemonRunning, setDaemonRunning] = useState<boolean | null>(null);
  // 冷启动宽限期：守护是独立进程，刚起窗口时还没注册到进程表，
  // 直接报「未启动」会误导用户；8 秒内统一显示「启动中…」。
  const [daemonBootUntil, setDaemonBootUntil] = useState(() => Date.now() + 8000);

  const toast = useCallback((msg: string, ok = true) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, msg, ok }]);
    window.setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 3200);
  }, []);

  const refresh = useCallback(() => setRefreshKey((k) => k + 1), []);

  const setView = useCallback((v: string, opts?: { keyword?: string; back?: boolean }) => {
    if (opts?.back) setViewReturn(null);
    else if (opts?.keyword && v === 'library' && view !== 'library') setViewReturn(view);
    setPendingKeyword(opts?.keyword ?? null);
    setViewState(v);
    document.title = `Magic Video · ${(VIEW_META[v] || [])[0] || v}`;
    if (stageActive) void call('embed_stop').catch(() => {});
    setStageActive(false);
    window.scrollTo?.(0, 0);
  }, [view, stageActive]);

  const goBack = useCallback(() => {
    const target = viewReturn || 'home';
    setViewReturn(null);
    setViewState(target);
  }, [viewReturn]);

  const toggleTheme = useCallback(() => {
    setTheme((prev) => {
      const next = prev === 'dark' ? 'light' : 'dark';
      applyTheme(next);
      void call('set_theme', next)
        .then(() => call('sync_native_theme'))
        .catch(() => {});
      return next;
    });
  }, []);

  const setPosterColumns = useCallback((n: number, persist = false) => {
    const v = Number(n);
    const cols = v >= 2 && v <= 10 ? Math.round(v) : 0;
    setPosterColumnsState(cols);
    const root = document.documentElement.style;
    if (cols) {
      root.setProperty('--poster-cols', String(cols));
      root.setProperty('--poster-min', '0px');
    } else {
      root.removeProperty('--poster-cols');
      root.removeProperty('--poster-min');
    }
    // 工具栏就地改列数时单键持久化；回填设置页 / 启动时传 false，不回写。
    if (persist) void call('save_settings', { poster_columns: cols }).catch(() => {});
  }, []);

  // 初始主题 / 海报列数从设置回填
  useEffect(() => {
    applyTheme(theme);
    document.title = `Magic Video · ${(VIEW_META[initialView] || [])[0] || initialView}`;
    void (async () => {
      try {
        const s = await call<any>('get_settings');
        if (s && s.theme) { setTheme(s.theme === 'dark' ? 'dark' : 'light'); applyTheme(s.theme); }
        if (s && s.poster_columns != null) setPosterColumns(s.poster_columns);
        if (s && s.embed_player != null) setEmbeddedMode(!!s.embed_player);
      } catch (_) { /* 后端未就绪 */ }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const refreshEmbedState = useCallback(async () => {
    try {
      const s = await call<any>('embed_status');
      setEmbeddedMode(!!s.enabled);
    } catch (_) { /* 后端未就绪 */ }
  }, []);

  const openStage = useCallback((title?: string) => {
    setStageTitle(title || '正在播放');
    setStageActive(true);
    setStageZoom(false);
  }, []);
  const closeStage = useCallback(() => {
    setStageActive(false);
    setStageZoom(false);
    void call('embed_stop').catch(() => {});
  }, []);
  const toggleStageZoom = useCallback(() => {
    setStageZoom((z) => {
      const next = !z;
      if (!stageActive && !embeddedMode) void call('player_control', 'fullscreen').catch(() => {});
      if (next && stageActive) void call('embed_sync', hostRect()).catch(() => {});
      return next;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stageActive, embeddedMode]);

  const hostRect = useCallback(() => {
    const host = document.getElementById('playerHost');
    if (!host) return { x: 0, y: 74, w: 960, h: 540, dpr: 1 };
    const r = host.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height, dpr: window.devicePixelRatio || 1 };
  }, []);

  const refreshSubtitles = useCallback(async () => {
    if (!playing.fileId && !playing.path) { setSubtitles([]); return; }
    try {
      const r = playing.fileId
        ? await call<any>('find_subtitles', playing.fileId)
        : await call<any>('find_subtitles', null, playing.path);
      const list = (r && r.ok && r.subtitles) || [];
      setSubtitles(list);
      const active = list.find((s: any) => s.active);
      setCurrentSubtitle(active ? active.path : (list.some((s: any) => String(s.path) === currentSubtitle) ? currentSubtitle : ''));
    } catch (_) { setSubtitles([]); }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [playing.fileId, playing.path]);

  useEffect(() => { void refreshSubtitles(); }, [refreshSubtitles]);

  const handleBt = useCallback((bt: any) => {
    if (bt && bt.show) toast(bt.message || '蓝牙音箱已断开，请在系统蓝牙设置里重新连接', true);
  }, [toast]);

  const startEmbedSync = useCallback((active: boolean) => {
    // 用闭包持有 active 引用；组件层用 useEffect 根据 stageActive 管理定时器。
  }, []);
  void startEmbedSync;

  const syncPlayerBar = useCallback((avail: boolean) => setPlayerAvailable(avail), []);

  const playId = useCallback(async (id: any, fromStart = false) => {
    const fid = Number(id);
    if (!embeddedMode) {
      const r = await call<any>('play_file', fid, fromStart).catch(() => ({ ok: false }));
      handleBt(r.bluetooth);
      if (r.ok) { setPlaying({ fileId: fid, path: null, title: r.title || '' }); syncPlayerBar(true); }
      toast(r.ok ? (r.position_ms ? `从 ${fmtMs(r.position_ms)} 继续播放` : '已开始播放') : (r.error || '播放失败'), r.ok);
      return;
    }
    openStage('正在载入…');
    const r = await call<any>('play_embedded', fid, fromStart, hostRect()).catch(() => ({ ok: false }));
    handleBt(r.bluetooth);
    if (!r.ok) { closeStage(); toast(r.error || '播放失败', false); return; }
    if (!r.embedded) { setPlaying({ fileId: fid, path: null, title: '' }); closeStage(); toast(r.reason || '已自动降级为独立窗口播放', true); return; }
    setPlaying({ fileId: fid, path: null, title: r.title || '' });
    setStageTitle(r.title || '正在播放');
    syncPlayerBar(true);
    toast(r.position_ms ? `从 ${fmtMs(r.position_ms)} 继续播放（软件内）` : '已在软件内开始播放');
  }, [embeddedMode, hostRect, openStage, closeStage, handleBt, syncPlayerBar]);

  const playPath = useCallback(async (path: string) => {
    if (!embeddedMode) {
      const r = await call<any>('play_external', path).catch(() => ({ ok: false }));
      handleBt(r.bluetooth);
      if (r.ok) { setPlaying({ fileId: null, path, title: path.split(/[\\/]/).pop() || '' }); syncPlayerBar(true); }
      toast(r.ok ? '已开始播放' : (r.error || '播放失败'), r.ok);
      return;
    }
    const title = path.split(/[\\/]/).pop() || '';
    openStage(title);
    const r = await call<any>('play_embedded_path', path, hostRect()).catch(() => ({ ok: false }));
    handleBt(r.bluetooth);
    if (!r.ok || !r.embedded) { closeStage(); toast(r.error || r.reason || '已降级为独立窗口播放', !r.ok); return; }
    setPlaying({ fileId: null, path, title: r.title || title });
    setStageTitle(r.title || title);
    syncPlayerBar(true);
  }, [embeddedMode, hostRect, openStage, closeStage, handleBt, syncPlayerBar]);

  const playerControl = useCallback(async (action: string) => {
    const r = await call<any>('player_control', action).catch(() => ({ ok: false }));
    if (!r.ok) toast(r.error || '播放控制失败', false);
    else { void updatePlayerChip(); syncPlayerBar(true); }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [toast, syncPlayerBar]);

  const playerAdjacent = useCallback(async (dir: 'prev' | 'next') => {
    // 冷启动 / 外部启动 PotPlayer 时 playing.fileId 可能还没同步，先主动拉一次真实状态，
    // 避免按钮在 3 秒轮询到达前误报「请先从媒体库播放」。
    let fid = playing.fileId;
    if (!fid) {
      const s = await call<any>('get_player_status').catch(() => null);
      const live = typeof s?.file_id === 'number' ? s.file_id : null;
      if (live) {
        fid = live;
        setPlaying((prev) => ({ ...prev, fileId: live,
          title: (typeof s?.title_cn === 'string' && s.title_cn) ? s.title_cn : prev.title }));
      }
    }
    if (!fid) { toast('请先从媒体库或剧集墙播放一集', false); return; }
    const r = await call<any>('player_adjacent', fid, dir).catch(() => ({ ok: false }));
    if (!r.ok) { toast(r.error || '没有相邻剧集', false); return; }
    toast(`${dir === 'prev' ? '上一集' : '下一集'}：${r.title}（${r.index}/${r.total}）`);
    await playId(r.file_id, true);
  }, [playing.fileId, toast, playId]);

  const playerFastForward = useCallback(async () => {
    const r = await call<any>('player_fast_forward', 85).catch(() => ({ ok: false }));
    if (!r.ok) { toast(r.error || '快进失败', false); return; }
    toast(r.at_end ? '已经到片尾了' : `已快进 ${fmtMs(r.delta_ms)}（当前 ${fmtMs(r.target_ms)}）`, !r.at_end);
    void updatePlayerChip();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [toast]);

  const changeSubtitle = useCallback(async (value: string) => {
    if (!playing.fileId && !playing.path) return;
    let r: any;
    if (value === '__off__') {
      r = playing.fileId
        ? await call('clear_subtitle', playing.fileId)
        : await call('clear_subtitle', null, playing.path);
    } else {
      r = playing.fileId
        ? await call('select_subtitle', value, playing.fileId)
        : await call('select_subtitle', value, null, playing.path);
    }
    if (!r || !r.ok) { toast((r && r.error) || '字幕设置失败', false); return; }
    setCurrentSubtitle(value === '__off__' ? '' : value);
    toast(value === '__off__' ? '已关闭字幕，正在重新播放…' : '字幕已切换，正在重新播放…', true);
    // 带断点重播：同名 .ass 会被 PotPlayer 自动加载
    if (playing.fileId) await playId(playing.fileId, false);
    else await playPath(playing.path!);
    await refreshSubtitles();
  }, [playing, toast, playId, playPath, refreshSubtitles]);

  const updatePlayerChip = useCallback(async () => {
    try {
      const s = await call<any>('get_player_status');
      setPlayerAvailable(!!s.available);
      // 同步完整实时状态给订阅者（「正在播放」进度条）：每 3 秒自动刷新，
      // 不再只在手动刷新时更新。字段浅比较，无变化不触发重渲染。
      setPlayerStatus((prev) => {
        const next = s || {};
        const keys = ['available', 'title_cn', 'media_name', 'position_ms', 'duration_ms',
          'percent', 'state', 'healthy', 'file_id'];
        const changed = keys.some((k) => prev[k] !== next[k]);
        return changed ? next : prev;
      });
      // 上一集/下一集按钮依赖 playing.fileId。PotPlayer 自己换集、外部启动或应用重启后，
      // 前端不会收到 playId 的 setPlaying，fileId 会过时/为 null → 按钮看似「没用」。
      // 后端 get_player_status 已从当前媒体反查 file_id，这里同步回来（仅变化时更新，
      // 避免每 3 秒重渲染）；file_id 为空时保留现状，不误清外部路径播放的状态。
      const sid = typeof s?.file_id === 'number' ? s.file_id : null;
      if (sid != null) {
        setPlaying((prev) => {
          if (prev.fileId === sid) return prev;
          return { ...prev, fileId: sid,
            title: (typeof s?.title_cn === 'string' && s.title_cn) ? s.title_cn : prev.title };
        });
      }
    } catch (_) { /* 忽略 */ }
  }, []);
  void updatePlayerChip;

  const refreshDaemon = useCallback(async () => {
    try {
      const st = await call<any>('daemon_running');
      const running = !!(st && (st.running || st.ok));
      setDaemonRunning(running);
      if (running) setDaemonBootUntil(0);
    } catch (_) { setDaemonRunning(false); }
  }, []);

  // 定时：播放器状态 3s、守护状态 8s；切回窗口立即重查，不等下一个 8 秒周期。
  useEffect(() => {
    // 独立面板窗口只渲染一个视图：不轮询播放器 / 守护，避免多开窗口各自起定时器。
    if (panelMode) return;
    void updatePlayerChip();
    void refreshDaemon();
    void call('sync_native_theme').catch(() => {});
    const onFocus = () => { void refreshDaemon(); void updatePlayerChip(); };
    window.addEventListener('focus', onFocus);
    const t1 = window.setInterval(() => void updatePlayerChip(), 3000);
    const t2 = window.setInterval(() => void refreshDaemon(), 8000);
    return () => {
      window.removeEventListener('focus', onFocus);
      window.clearInterval(t1);
      window.clearInterval(t2);
    };
  }, [updatePlayerChip, refreshDaemon, panelMode]);

  // 内嵌播放期间同步矩形
  useEffect(() => {
    if (!stageActive || !embeddedMode) return;
    const t = window.setInterval(() => { void call('embed_sync', hostRect()).catch(() => {}); }, 700);
    const onResize = () => {
      window.clearTimeout((window as any).__mvResize);
      (window as any).__mvResize = window.setTimeout(() => void call('embed_sync', hostRect()).catch(() => {}), 120);
    };
    window.addEventListener('resize', onResize);
    return () => { window.clearInterval(t); window.removeEventListener('resize', onResize); };
  }, [stageActive, embeddedMode, hostRect]);

  // 对话框：用 Promise + state 驱动，替代命令式 createElement
  const [dlgNode, setDlgNode] = useState<React.ReactNode>(null);
  const dialogs = useMemo<Dialogs>(() => ({
    confirm: (opts) => new Promise<boolean>((resolve) => {
      setDlgNode(<ConfirmDialog opts={opts} onDone={(v) => { setDlgNode(null); resolve(v); }} />);
    }),
    prompt: (opts) => new Promise<string | null>((resolve) => {
      setDlgNode(<PromptDialog opts={opts} onDone={(v) => { setDlgNode(null); resolve(v); }} />);
    }),
    cover: (opts) => new Promise<any>((resolve) => {
      setDlgNode(<CoverDialog opts={opts} toast={toast} onDone={(v) => { setDlgNode(null); resolve(v); }} />);
    }),
  }), [toast]);

  const value: AppCtx = {
    view, setView, viewReturn, goBack, pendingKeyword,
    clearPendingKeyword: () => setPendingKeyword(null),
    theme, toggleTheme, posterColumns, setPosterColumns,
    embeddedMode, setEmbeddedMode, refreshEmbedState,
    stageActive, stageTitle, openStage, closeStage, stageZoom, toggleStageZoom,
    playing, setPlaying, playerAvailable, setPlayerAvailable, playerStatus,
    subtitles, setSubtitles, currentSubtitle, setCurrentSubtitle,
    toast, toasts, dialogs, refreshKey, refresh, panelMode, pwaServed,
    refreshDaemon, daemonRunning, daemonBootUntil, playId, playPath, playerControl, playerAdjacent,
    playerFastForward, changeSubtitle, hostRect,
  };

  return (
    <Ctx.Provider value={value}>
      {children}
      <div className="toast-stack">
        {toasts.map((t) => <div key={t.id} className={`toast-item ${t.ok ? '' : 'is-error'}`}>{t.msg}</div>)}
      </div>
      {dlgNode}
    </Ctx.Provider>
  );
}

// ---- 三类模态对话框（替代 createElement 命令式实现）----
function ConfirmDialog({ opts, onDone }: { opts: ConfirmOpts; onDone: (v: boolean) => void }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onDone(false); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [onDone]);
  const danger = opts.danger !== false;
  return (
    <div className="modal-layer" onClick={(e) => { if (e.target === e.currentTarget) onDone(false); }}>
      <div className="modal-box" role="dialog" aria-modal="true">
        <h3>{opts.title}</h3>
        {danger && <div className="modal-warning">⚠️ 此操作非常危险，可能导致不可逆的数据丢失！</div>}
        <p className="modal-msg">{opts.message}</p>
        {opts.note ? <p className="modal-note">{opts.note}</p> : null}
        {opts.items && opts.items.length ? (
          <div className="modal-list">{opts.items.map((t, i) => <div className="mono" key={i}>{t}</div>)}</div>
        ) : null}
        <div className="modal-actions">
          <button className="btn" autoFocus onClick={() => onDone(false)}>取消</button>
          <button className={`btn ${danger ? 'btn-danger' : 'btn-primary'}`} onClick={() => onDone(true)}>
            {opts.confirmText || '确认删除'}
          </button>
        </div>
      </div>
    </div>
  );
}

function PromptDialog({ opts, onDone }: {
  opts: { title: string; message: string; value?: string; confirmText?: string };
  onDone: (v: string | null) => void;
}) {
  const [val, setVal] = useState(opts.value || '');
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    inputRef.current?.focus(); inputRef.current?.select();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onDone(null);
      if (e.key === 'Enter' && (e.target as HTMLElement)?.id === 'modalInput') onDone(val.trim());
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [onDone, val]);
  return (
    <div className="modal-layer" onClick={(e) => { if (e.target === e.currentTarget) onDone(null); }}>
      <div className="modal-box" role="dialog" aria-modal="true">
        <h3>{opts.title}</h3>
        <p className="modal-msg">{opts.message}</p>
        <input ref={inputRef} id="modalInput" className="input" value={val} onChange={(e) => setVal(e.target.value)} autoComplete="off" />
        <div className="modal-actions">
          <button className="btn" onClick={() => onDone(null)}>取消</button>
          <button className="btn btn-primary" onClick={() => onDone(val.trim())}>{opts.confirmText || '保存'}</button>
        </div>
      </div>
    </div>
  );
}

function CoverDialog({ opts, toast, onDone }: {
  opts: { title: string }; toast: (m: string, ok?: boolean) => void; onDone: (v: any) => void;
}) {
  const [chosen, setChosen] = useState<{ srcType: string; data: string } | null>(null);
  const [preview, setPreview] = useState('');
  const [status, setStatus] = useState('未选择图片');
  const [url, setUrl] = useState('');
  const setChosenFn = (srcType: string, data: string, note: string, prev?: string) => {
    setChosen({ srcType, data }); setStatus(note); setPreview(prev || data);
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onDone(null); };
    const onPaste = (e: ClipboardEvent) => {
      const items = Array.from(e.clipboardData?.items || []);
      for (const item of items) {
        if (item.type && item.type.startsWith('image/')) {
          const file = item.getAsFile(); if (!file) continue;
          const reader = new FileReader();
          reader.onload = () => setChosenFn('datauri', String(reader.result), `已粘贴图片（${Math.round(file.size / 1024)} KB）`, String(reader.result));
          reader.readAsDataURL(file); e.preventDefault(); return;
        }
      }
      const text = (e.clipboardData?.getData('text') || '').trim();
      if (/^https?:\/\//i.test(text)) { setUrl(text); setChosenFn('url', text, '已粘贴图片网址', text); e.preventDefault(); }
    };
    document.addEventListener('keydown', onKey);
    document.addEventListener('paste', onPaste);
    return () => { document.removeEventListener('keydown', onKey); document.removeEventListener('paste', onPaste); };
  }, [onDone]);
  const pickFile = async () => {
    const r = await call<any>('choose_image_file').catch(() => ({ ok: false }));
    if (r.ok && r.path) { setChosen({ srcType: 'path', data: r.path }); setStatus(`已选择本地文件：${r.path}`); setPreview(''); }
    else if (r.error && r.error !== '已取消') toast(r.error, false);
  };
  const clearCover = async () => {
    const r = await call<any>('clear_cover', opts.title).catch(() => ({ ok: false }));
    if (r.ok) {
      invalidateCoverCache(opts.title); // 只失效这张卡，避免整墙封面重传
      toast('已恢复自动封面，可重新抓取');
      onDone({ clear: true });
    } else toast(r.error || '撤销失败', false);
  };
  return (
    <div className="modal-layer" onClick={(e) => { if (e.target === e.currentTarget) onDone(null); }}>
      <div className="modal-box cover-modal" role="dialog" aria-modal="true">
        <h3>设定封面 · {opts.title}</h3>
        <p className="modal-msg">自动抓取拿错图时，直接在这里换一张。三种方式任选其一：</p>
        <div className="cover-drop">
          <div className="cover-preview">{preview ? <img src={preview} alt="封面预览" /> : <span>预览区</span>}</div>
          <div className="hint">按 <b>Ctrl + V</b> 粘贴截图/图片，或点下面的按钮选择文件</div>
        </div>
        <div className="btn-row">
          <button className="btn btn-sm" onClick={() => void pickFile()}>选择本地图片…</button>
          <button className="btn btn-sm" onClick={() => void clearCover()} title="撤销人工封面，恢复自动抓取">恢复自动</button>
        </div>
        <div className="field"><label>或粘贴图片网址（http/https）</label>
          <input className="input" value={url} placeholder="https://example.com/poster.jpg" autoComplete="off"
            onChange={(e) => {
              const v = e.target.value.trim(); setUrl(e.target.value);
              if (/^https?:\/\//i.test(v)) setChosenFn('url', v, '将按这个地址下载图片', v);
              else { setChosen(null); setStatus('未选择图片'); }
            }} />
        </div>
        <p className="hint">{status}</p>
        <div className="modal-actions">
          <button className="btn" onClick={() => onDone(null)}>取消</button>
          <button className="btn btn-primary" disabled={!chosen} onClick={() => onDone(chosen)}>保存封面</button>
        </div>
      </div>
    </div>
  );
}
