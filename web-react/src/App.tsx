// 主应用框架：React 组件化替代原 engine.js 的全局 DOM 委托。
// 侧栏 / 顶栏 / 播放舞台 / 设置浮层 / 标题菜单全部由 React state 驱动。
import React, { useEffect, useRef, useState } from 'react';
import { call } from './bridge/api';
import { AppProvider, useApp, VIEW_META } from './state/store';
import { Btn } from './ui/common';
import { warmCoverCache } from './utils/covers';
import { HomeView } from './views/Home';
import { ContinueView } from './views/Continue';
import { HistoryView } from './views/History';
import { LibraryView } from './views/Library';
import { PostersView } from './views/Posters';
import { StatsView } from './views/Stats';
import { QuickSearchView } from './views/QuickSearch';
import { WebSearchView } from './views/WebSearch';
import { WatchedView } from './views/Watched';
import { WatchlistView } from './views/Watchlist';
import { ProcessesView } from './views/Processes';
import { ImportView } from './views/Import';
import { ScanView } from './views/Scan';
import { SettingsView } from './views/Settings';

const NAV: [string, string, string][] = [
  ['home', '总览', 'ni-home'], ['continue', '继续观看', 'ni-play'], ['history', '历史记录', 'ni-clock'],
  ['library', '媒体库', 'ni-grid'], ['stats', '观影报告', 'ni-stats'], ['posters', '剧集墙', 'ni-poster'],
  ['quicksearch', '全盘快搜', 'ni-search'], ['websearch', '网页搜索', 'ni-web'],
  ['watched', '看过的列表', 'ni-check'], ['watchlist', '追剧列表', 'ni-track'], ['processes', '后台进程', 'ni-process'],
];

const ICONS: Record<string, React.ReactNode> = {
  'ni-home': <><path d="M3 10.5 12 3l9 7.5" /><path d="M5 9.5V21h14V9.5" /><path d="M9.5 21v-6h5v6" /></>,
  'ni-play': <><circle cx="12" cy="12" r="9" /><path d="M10 8.3 16.2 12 10 15.7z" /></>,
  'ni-clock': <><circle cx="12" cy="12" r="9" /><path d="M12 7v5.3l3.6 2.1" /></>,
  'ni-grid': <><rect x="3" y="3" width="7.5" height="7.5" rx="1.6" /><rect x="13.5" y="3" width="7.5" height="7.5" rx="1.6" /><rect x="3" y="13.5" width="7.5" height="7.5" rx="1.6" /><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.6" /></>,
  'ni-stats': <><path d="M4 20V10" /><path d="M10 20V4" /><path d="M16 20v-7" /><path d="M22 20H2" /></>,
  'ni-poster': <><rect x="3" y="4" width="18" height="16" rx="2" /><path d="m3 16 5-5 4 4 3-3 6 6" /><circle cx="8.5" cy="8.5" r="1.4" /></>,
  'ni-search': <><circle cx="10.5" cy="10.5" r="6.5" /><path d="m15.5 15.5 5 5" /></>,
  'ni-web': <><circle cx="12" cy="12" r="9" /><path d="M3.2 9.5h17.6M3.2 14h17.6" /><path d="M12 3c-2.6 2.4-2.6 15.6 0 18M12 3c2.6 2.4 2.6 15.6 0 18" /></>,
  'ni-check': <><circle cx="12" cy="12" r="9" /><path d="m7.8 12.4 2.9 2.9 5.5-6" /></>,
  'ni-track': <><path d="M4 5h16M4 10h10" /><path d="M17.5 15v6M14.5 18h6" /></>,
  'ni-process': <><rect x="3" y="4" width="18" height="6" rx="1.6" /><rect x="3" y="14" width="18" height="6" rx="1.6" /><path d="M7 7h.01M7 17h.01" /><path d="M11 7h6M11 17h6" /></>,
  'ni-import': <><path d="M12 3v11" /><path d="m8 10.5 4 4 4-4" /><path d="M4 17v3h16v-3" /></>,
  'ni-folder': <><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" /></>,
  'ni-gear': <><circle cx="12" cy="12" r="3.2" /><path d="M12 2.5v2.3M12 19.2v2.3M4.5 4.5l1.6 1.6M17.9 17.9l1.6-1.6M2.5 12h2.3M19.2 12h2.3M4.5 19.5l1.6-1.6M17.9 6.1l1.6-1.6" /></>,
};

function Icon({ name }: { name: string }) {
  return <svg viewBox="0 0 24 24">{ICONS[name]}</svg>;
}

function renderView(view: string, panelMode: string) {
  switch (view) {
    case 'home': return <HomeView />;
    case 'continue': return <ContinueView />;
    case 'history': return <HistoryView />;
    case 'library': return <LibraryView mode="library" />;
    case 'scan': return <ScanView />;
    case 'import': return <ImportView />;
    case 'posters': return <PostersView />;
    case 'stats': return <StatsView />;
    case 'quicksearch': return <QuickSearchView />;
    case 'websearch': return <WebSearchView />;
    case 'watched': return <WatchedView />;
    case 'watchlist': return <WatchlistView />;
    case 'processes': return <ProcessesView />;
    case 'settings': return <SettingsView panelMode={panelMode} />;
    default: return <HomeView />;
  }
}

function Shell() {
  const app = useApp();
  const {
    view, setView, theme, toggleTheme, embeddedMode, setEmbeddedMode, refreshEmbedState,
    stageActive, stageTitle, closeStage, stageZoom, toggleStageZoom, panelMode,
    playerAvailable, playing, subtitles, currentSubtitle, setCurrentSubtitle,
    playerControl, playerAdjacent, playerFastForward, toast, daemonRunning, daemonBootUntil, refreshKey,
    changeSubtitle,
  } = app;
  const [titleMenuOpen, setTitleMenuOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [btAlert, setBtAlert] = useState<{ show: boolean; message: string }>({ show: false, message: '' });
  const [speed, setSpeed] = useState('1');
  const speedRef = useRef<HTMLSelectElement>(null);

  useEffect(() => { void refreshEmbedState(); }, [refreshEmbedState]);
  useEffect(() => { void warmCoverCache(); }, []);

  // 蓝牙提示：后端可能在 play 回包里要求弹提示
  useEffect(() => {
    const onBt = (e: Event) => {
      const d = (e as CustomEvent).detail || {};
      setBtAlert({ show: true, message: d.message || '蓝牙音箱已断开，请在系统蓝牙设置里重新连接' });
    };
    window.addEventListener('mv-bluetooth-tip', onBt);
    return () => window.removeEventListener('mv-bluetooth-tip', onBt);
  }, []);

  // Esc 关闭浮层 / 菜单
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setTitleMenuOpen(false);
        setSettingsOpen(false);
        if (panelMode) void call('close_panel', panelMode);
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);

  // panel 模式：设置相关入口在主内容里，不弹浮层
  const openSettings = () => {
    setTitleMenuOpen(false);
    if (panelMode) setView('settings');
    else setSettingsOpen(true);
  };
  const goto = (v: string, opts?: any) => {
    setTitleMenuOpen(false);
    // 设置 / 扫描目录 / 导入列表是独立原生窗口，主窗口只负责开窗。
    if (v === 'settings' || v === 'scan' || v === 'import') { void call('open_panel', v); return; }
    setView(v, opts);
  };

  const meta = VIEW_META[view] || [view, ''];
  const setSpeedAll = async (v: string) => {
    setSpeed(v);
    const r = await call<any>('player_speed', Number(v));
    if (!r.ok) toast(r.error || '倍速设置失败', false);
    else toast(r.exact ? `倍速已设为 ${r.actual}×` : `已设为 ${r.actual}×（本机步进 ${r.step}）`, true);
  };
  const onSubtitleChange = async (v: string) => {
    setCurrentSubtitle(v);
    await changeSubtitle(v);
  };

  const playerBar = (
    <div className="player-bar" id="playerBar" hidden={!playerAvailable}>
      <button className="pbtn" title="上一集" onClick={() => void playerAdjacent('prev')}>⏮</button>
      <button className="pbtn" title="播放 / 暂停" onClick={() => void playerControl('play_pause')}>⏯</button>
      <button className="pbtn" title="停止" onClick={() => void playerControl('stop')}>■</button>
      <button className="pbtn" title="下一集" onClick={() => void playerAdjacent('next')}>⏭</button>
      <button className="pbtn" title="快进 1 分 25 秒" onClick={() => void playerFastForward()}>⏩</button>
      <select className="input pbar-speed" value={speed} onChange={(e) => void setSpeedAll(e.target.value)} aria-label="播放倍速" title="播放倍速">
        <option value="1">1.0×</option><option value="1.25">1.25×</option><option value="1.5">1.5×</option><option value="2">2.0×</option>
      </select>
      <select className="input pbar-subtitle" value={currentSubtitle} onChange={(e) => void onSubtitleChange(e.target.value)}
        aria-label="外置字幕" title="切换外置字幕" hidden={!subtitles.length}>
        <option value="">不显示</option>
        {subtitles.map((s: any, i: number) => <option key={i} value={s.path}>{s.label || s.name || s.path}</option>)}
      </select>
      <button className="pbtn" title="全屏 / 还原" onClick={toggleStageZoom}>⛶</button>
    </div>
  );

  if (panelMode) {
    return (
      <div className="app panel-app">
        <main className="main">
          <div className="panel-topbar" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', padding: '8px 12px', borderBottom: '1px solid #2a3040' }}>
            <span>{meta[0]}</span>
            <button className="modal-x" title="关闭（Esc）" aria-label="关闭"
              onClick={() => void call('close_panel', panelMode)}>✕</button>
          </div>
          <div className="content" id="content">{renderView(view, panelMode)}</div>
        </main>
      </div>
    );
  }

  return (
    <>
      <div className="app">
        <aside className="sidebar">
          <div className="brand">
            <div className="logo"><span /></div>
            <div className="brand-text">
              <div className="brand-title-row">
                <h1>Magic Video</h1>
                <button className="title-menu-btn" onClick={() => setTitleMenuOpen((o) => !o)}
                  title="更多功能：导入列表 / 扫描目录 / 设置" aria-haspopup="menu" aria-expanded={titleMenuOpen}>
                  <svg viewBox="0 0 24 24"><path d="m7 10 5 5 5-5" /></svg>
                </button>
                {titleMenuOpen ? <div className="title-menu" role="menu">
                  <button className="nav-item menu-item" onClick={() => goto('import')} role="menuitem">
                    <span className="nav-icon ni-import"><Icon name="ni-import" /></span>导入列表</button>
                  <button className="nav-item menu-item" onClick={() => goto('scan')} role="menuitem">
                    <span className="nav-icon ni-folder"><Icon name="ni-folder" /></span>扫描目录</button>
                  <div className="menu-sep" role="separator" />
                  <button className="nav-item menu-item" onClick={openSettings} role="menuitem">
                    <span className="nav-icon ni-gear"><Icon name="ni-gear" /></span>设置</button>
                </div> : null}
              </div>
              <p>本地视频管理</p>
            </div>
          </div>
          <nav className="nav" id="mainNav">
            {NAV.map(([id, label, icon]) => (
              <button key={id} className={`nav-item ${view === id ? 'active' : ''}`} data-view={id} onClick={() => goto(id)}>
                <span className={`nav-icon ${icon}`}><Icon name={icon} /></span>{label}</button>
            ))}
          </nav>
          <div className="sidebar-foot">
            <div className="daemon-state" title="后台记录默认随软件启动，可在设置里关闭">
              <span className={`dot ${daemonRunning === false ? 'gray' : ''}`} />
              <span>{daemonRunning === null ? '检测后台记录…'
                : daemonRunning ? '后台记录运行中'
                  : (daemonBootUntil && Date.now() < daemonBootUntil ? '后台记录启动中…' : '后台记录已关闭 · 设置里可开启')}</span>
            </div>
            <div className="version" id="versionText">v0.1.13</div>
          </div>
        </aside>
        <main className="main">
          <header className="topbar">
            <div className="topbar-title"><h2 id="viewTitle">{meta[0]}</h2><p id="viewSubtitle">{meta[1]}</p></div>
            <div className="topbar-right">
              {playerBar}
              <div className="player-chip" id="playerChip">
                <span className={`dot ${playerAvailable ? '' : 'gray'}`} />
                <span>{playerAvailable ? `PotPlayer · ${playing.title || '已连接'}` : 'PotPlayer 未运行'}</span>
              </div>
              <button className={`embed-btn ${embeddedMode ? 'on' : ''}`} id="embedToggle"
                title={embeddedMode ? '当前：软件内播放（点击改为独立窗口）' : '当前：独立窗口播放'}
                onClick={() => void call('set_embed_player', !embeddedMode).then(() => refreshEmbedState())}>
                <span className="embed-dot" id="embedDot" /><span id="embedLabel">{embeddedMode ? '内嵌播放' : '独立窗口'}</span>
              </button>
              <button className="theme-btn" id="themeToggle" title="切换黑 / 白主题" onClick={toggleTheme}>
                <span id="themeIcon">{theme === 'dark' ? '☀' : '☾'}</span><span id="themeLabel">{theme === 'dark' ? '浅色' : '深色'}</span>
              </button>
            </div>
          </header>
          <div className="content" id="content" key={view}>{renderView(view, panelMode)}</div>
          <div className={`player-stage ${stageZoom ? 'stage-zoom' : ''}`} id="playerStage" hidden={!stageActive}>
            <div className="player-stage-bar">
              <div className="player-stage-title"><b id="playerStageTitle">{stageTitle}</b>
                <span className="hint" id="playerStageHint">播放器已嵌入本窗口，进度照常自动记录</span></div>
              <div className="btn-row">
                <Btn onClick={() => void call('embed_sync', app.hostRect())}>重排画面</Btn>
                <Btn onClick={closeStage}>退出内嵌播放</Btn>
              </div>
            </div>
            <div className="player-host" id="playerHost"><div className="player-holder" /></div>
            <div className="player-controls">
              <div className="player-controls-side"><span className="hint" id="playerEpisodeHint">{playing.title}</span></div>
              <div className="player-controls-center">
                <Btn onClick={() => void playerAdjacent('prev')}>⏮ 上一集</Btn>
                <Btn className="btn-primary player-play" onClick={() => void playerControl('play_pause')}>▶ 播放/暂停</Btn>
                <Btn onClick={() => void playerControl('stop')}>■ 停止</Btn>
                <Btn onClick={() => void playerAdjacent('next')}>下一集 ⏭</Btn>
                <Btn onClick={() => void playerFastForward()}>⏩ 快进 1:25</Btn>
                <select className="input player-speed" ref={speedRef} value={speed} onChange={(e) => void setSpeedAll(e.target.value)} aria-label="播放倍速">
                  <option value="1">1.0×</option><option value="1.25">1.25×</option><option value="1.5">1.5×</option><option value="2">2.0×</option>
                </select>
                <select className="input player-subtitle" value={currentSubtitle} onChange={(e) => void onSubtitleChange(e.target.value)} hidden={!subtitles.length}>
                  <option value="">不显示</option>
                  {subtitles.map((s: any, i: number) => <option key={i} value={s.path}>{s.label || s.name || s.path}</option>)}
                </select>
              </div>
              <div className="player-controls-side right">
                <Btn onClick={toggleStageZoom}>{stageZoom ? '⛶ 还原' : '⛶ 全屏'}</Btn>
              </div>
            </div>
          </div>
        </main>
      </div>

      {settingsOpen ? <div className="settings-modal-root">
        <div className="modal-backdrop" onClick={() => setSettingsOpen(false)} />
        <div className="modal-dialog settings-dialog" role="dialog" aria-modal="true" aria-labelledby="settingsTitle">
          <div className="settings-head"><h2 id="settingsTitle">设置</h2>
            <button className="modal-x" onClick={() => setSettingsOpen(false)} title="关闭（Esc）" aria-label="关闭">✕</button></div>
          <SettingsView panelMode="" />
        </div>
      </div> : null}

      {btAlert.show ? <div className="bt-alert">
        <div>{btAlert.message}</div>
        <div style={{ marginTop: 9, display: 'flex', gap: 8 }}>
          <Btn className="btn-primary" onClick={() => void call('open_bluetooth_settings')}>打开蓝牙设置</Btn>
          <Btn onClick={() => setBtAlert({ show: false, message: '' })}>知道了</Btn>
        </div>
      </div> : null}
    </>
  );
}

export default function App() {
  return <AppProvider><Shell /></AppProvider>;
}
