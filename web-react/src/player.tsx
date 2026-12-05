// PWA / 远程播放器页：React hooks 重写，保持与后端的全部 HTTP API 契约。
// 与桌面端不同，这里走 fetch + X-Magic-Token，不依赖 pywebview bridge。
import React, { StrictMode, useCallback, useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';

type Sub = { index: number; name: string; score?: number };

function useQuery() { return new URLSearchParams(location.search); }

function PlayerPage() {
  const qs = useQuery();
  const id = parseInt(qs.get('id') || '0', 10);
  const tokenRef = useRef(qs.get('token') || localStorage.getItem('mv_token') || sessionStorage.getItem('mv_token') || '');
  const token = tokenRef.current;
  useEffect(() => {
    if (token) { localStorage.setItem('mv_token', token); sessionStorage.setItem('mv_token', token); }
  }, [token]);

  const videoRef = useRef<HTMLVideoElement>(null);
  const [title, setTitle] = useState('正在载入…');
  const [fname, setFname] = useState('正在准备视频…');
  const [msg, setMsg] = useState('正在检测视频格式，请稍候');
  const [isErr, setIsErr] = useState(false);
  const [showStage, setShowStage] = useState(true);
  const [progress, setProgress] = useState(0);
  const [showBar, setShowBar] = useState(false);
  const [showRetry, setShowRetry] = useState(false);
  const [status, setStatus] = useState('');
  const [subs, setSubs] = useState<Sub[]>([]);
  const [subIndex, setSubIndex] = useState(-1);
  const [cacheMsg, setCacheMsg] = useState('');
  const [cacheBusy, setCacheBusy] = useState(false);

  const resumeMs = useRef(0);
  const durationFallback = useRef(0);
  const pollTimer = useRef<number | null>(null);
  const lastSent = useRef(0);
  const stalledAt = useRef(0);
  const started = useRef(false);

  const api = useCallback((path: string, opts: RequestInit = {}) => {
    const headers = new Headers(opts.headers || {});
    headers.set('X-Magic-Token', token);
    return fetch(path, { ...opts, headers }).then(async (r) => {
      const t = await r.text();
      let j: any = null; try { j = JSON.parse(t); } catch (_) {}
      return { status: r.status, json: j };
    });
  }, [token]);

  const showSubtitle = useCallback((index: number) => {
    const v = videoRef.current;
    if (!v) return;
    Array.from(v.querySelectorAll('track')).forEach((t: any) => {
      try { t.track.mode = 'disabled'; } catch (_) {}
      v.removeChild(t);
    });
    if (index < 0 || index >= subs.length) return;
    const s = subs[index];
    const track = document.createElement('track');
    track.kind = 'subtitles';
    track.label = s.name;
    track.srclang = 'zh';
    track.src = `/api/subtitle/${id}/${index}?token=${encodeURIComponent(token)}`;
    track.addEventListener('error', () => setStatus(`字幕加载失败：${s.name}（可能是格式不支持）`));
    v.appendChild(track);
    window.setTimeout(() => { try { (track as any).track.mode = 'showing'; } catch (_) {} }, 30);
  }, [subs, id, token]);

  const play = useCallback((url: string) => {
    const v = videoRef.current;
    if (!v) return;
    setShowStage(false);
    const pos = v.currentTime;
    v.src = url;
    v.load();
    const onMeta = () => {
      v.removeEventListener('loadedmetadata', onMeta);
      const target = resumeMs.current > 30000 && isFinite(v.duration) && resumeMs.current < v.duration * 1000 * 0.95
        ? resumeMs.current / 1000 : pos;
      if (target > 0) { try { v.currentTime = target; } catch (_) {} }
      if (subs.length) showSubtitle(subIndex);
    };
    v.addEventListener('loadedmetadata', onMeta);
    v.play().catch(() => setStatus('点按画面开始播放'));
  }, [subs, subIndex, showSubtitle]);

  const setError = useCallback((text: string) => {
    setIsErr(true); setMsg(text); setShowBar(false); setShowRetry(true);
  }, []);

  const checkInfo = useCallback(async (): Promise<any> => {
    const r = await api('/api/video_info?id=' + id);
    if (r.status === 401) { setError('访问口令已失效，请返回首页重新输入。'); return null; }
    const j = r.json;
    if (!j || !j.ok) { setError((j && j.error) || `读取视频信息失败（HTTP ${r.status}）`); return null; }
    if (j.filename) setFname(j.filename);
    if (j.duration_ms > 0) durationFallback.current = j.duration_ms;
    return j;
  }, [api, id, setError]);

  const onTranscodeState = useCallback((st: any) => {
    if (!st) return;
    if (st.state === 'ready') {
      setProgress(100); setMsg('准备完成，开始播放'); setIsErr(false);
      play('/video/' + id + '?token=' + encodeURIComponent(token));
      return;
    }
    if (st.state === 'failed') { setError('转码失败：' + (st.error || '未知错误') + '。请确认本机 ffmpeg 可用。'); return; }
    setIsErr(false);
    if (st.state === 'idle') {
      setMsg('这是 Safari 不支持的格式（如 MKV/H265），正在准备转码…');
      api('/api/transcode', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ file_id: id }) })
        .then((r) => {
          if (r.status === 401) setError('访问口令已失效，请返回首页重新输入。');
          else if (r.json && r.json.ok === false && r.json.state === 'failed') setError('转码失败：' + (r.json.error || ''));
        }).catch(() => {});
    } else {
      setMsg('正在转码（' + (st.encoder === 'nvenc' ? '显卡加速' : 'CPU') + '），首次播放需等待，之后会缓存秒开…');
      setShowBar(true); setProgress(st.progress || 0);
    }
    pollTimer.current = window.setTimeout(() => {
      void checkInfo().then((j) => { if (j && j.transcode) onTranscodeState(j.transcode); });
    }, 1500);
  }, [api, id, token, play, setError, checkInfo]);

  const loadResume = useCallback(() => {
    return api('/api/bridge', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: 'get_continue_watching', args: [500] }),
    }).then((r) => {
      const rows = (r.json && r.json.ok && r.json.result) || [];
      for (const row of rows) {
        if (Number(row.file_id) === id) {
          resumeMs.current = Number(row.position_ms || 0);
          const t = row.work_title || row.display_title || row.filename;
          if (t) { setTitle(t); setFname(t); }
          break;
        }
      }
    }).catch(() => {});
  }, [api, id]);

  const loadSubtitles = useCallback(() => {
    return api('/api/subtitles?id=' + id).then((r) => {
      const list: Sub[] = (r.json && r.json.ok && r.json.result && r.json.result.subtitles) || [];
      setSubs(list);
      if (list.length) {
        setSubIndex(list[0].index);
        window.setTimeout(() => showSubtitle(list[0].index), 0);
        setStatus('已自动加载字幕：' + list[0].name);
      } else setStatus('未找到外置字幕（ASS/SRT 需与视频同目录）');
    }).catch(() => setStatus('字幕列表读取失败'));
  }, [api, id, showSubtitle]);

  const start = useCallback(() => {
    void loadResume();
    void checkInfo().then((j) => {
      if (!j) return;
      if (j.direct) play('/video/' + id + '?token=' + encodeURIComponent(token));
      else onTranscodeState(j.transcode);
      void loadSubtitles();
    });
  }, [loadResume, checkInfo, play, id, token, onTranscodeState, loadSubtitles]);

  useEffect(() => {
    if (!id || !token || started.current) {
      if (!id || !token) { setFname('缺少参数'); setIsErr(true); setMsg('缺少播放参数或访问口令，请从应用内重新打开。'); }
      return;
    }
    started.current = true;
    start();
    return () => { if (pollTimer.current) window.clearTimeout(pollTimer.current); };
  }, [id, token, start]);

  // 字幕切换
  const onSubChange = (v: string) => {
    const n = parseInt(v, 10);
    const idx = isNaN(n) ? -1 : n;
    setSubIndex(idx);
    showSubtitle(idx);
  };

  // 进度上报：timeupdate 驱动，sendBeacon 优先
  const report = useCallback((force: boolean, ended = false) => {
    const v = videoRef.current;
    if (!v) return;
    const pos = Math.floor((v.currentTime || 0) * 1000);
    if (!isFinite(pos) || pos < 0) return;
    const dur = (v.duration && isFinite(v.duration) && v.duration > 0) ? Math.floor(v.duration * 1000) : durationFallback.current;
    if (!force && Math.abs(pos - lastSent.current) < 3000) return;
    lastSent.current = pos;
    const payload = JSON.stringify({
      file_id: id, position_ms: pos, duration_ms: dur,
      completed: !!(ended || (dur && v.duration && isFinite(v.duration) && v.currentTime / v.duration >= 0.95)),
    });
    const url = '/api/report_progress?token=' + encodeURIComponent(token);
    if (navigator.sendBeacon) {
      try { if (navigator.sendBeacon(url, new Blob([payload], { type: 'application/json' }))) return; } catch (_) {}
    }
    api(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: payload }).catch(() => {});
  }, [api, id, token]);

  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    const onTime = () => report(false);
    const onPause = () => report(true);
    const onEnded = () => { report(true, true); setStatus('已看完，断点已清零。'); };
    const onWaiting = () => setStatus('缓冲中…');
    const onPlaying = () => { stalledAt.current = 0; setStatus(''); };
    const onStalled = () => {
      if (v.paused || !v.src || !isFinite(v.duration)) return;
      const pos = v.currentTime, now = Date.now();
      if (stalledAt.current && now - stalledAt.current < 6000) return;
      stalledAt.current = now;
      setStatus('连接停顿，正在恢复（进度不会丢）…');
      const fresh = v.src.split('&_r=')[0] + '&_r=' + now;
      v.src = fresh; v.load();
      const onMeta2 = () => {
        v.removeEventListener('loadedmetadata', onMeta2);
        try { v.currentTime = pos; } catch (_) {}
        v.play().catch(() => setStatus('点按画面继续播放'));
        if (subs.length) showSubtitle(subIndex);
      };
      v.addEventListener('loadedmetadata', onMeta2);
    };
    const onError = () => {
      const code = (v.error as any)?.code;
      const detail = code === 4 ? '文件不存在或路径失效' : code === 3 ? '解码失败（文件损坏或编码不支持）' : code === 2 ? '网络中断' : '未知解码错误';
      setError('视频加载失败：' + detail + '。若持续失败，请返回首页用浏览器打开同地址确认网络。');
    };
    const onPageHide = () => report(true);
    const onVis = () => { if (document.hidden) report(true); };
    v.addEventListener('timeupdate', onTime);
    v.addEventListener('pause', onPause);
    v.addEventListener('ended', onEnded);
    v.addEventListener('waiting', onWaiting);
    v.addEventListener('playing', onPlaying);
    v.addEventListener('stalled', onStalled);
    v.addEventListener('error', onError);
    v.addEventListener('pagehide', onPageHide);
    document.addEventListener('visibilitychange', onVis);
    return () => {
      v.removeEventListener('timeupdate', onTime); v.removeEventListener('pause', onPause);
      v.removeEventListener('ended', onEnded); v.removeEventListener('waiting', onWaiting);
      v.removeEventListener('playing', onPlaying); v.removeEventListener('stalled', onStalled);
      v.removeEventListener('error', onError); v.removeEventListener('pagehide', onPageHide);
      document.removeEventListener('visibilitychange', onVis);
    };
  }, [report, subs, subIndex, showSubtitle, setError]);

  const cacheVideo = () => {
    if (!('serviceWorker' in navigator) || !navigator.serviceWorker.controller) {
      setCacheMsg('离线缓存未就绪，请刷新页面后重试'); return;
    }
    setCacheBusy(true); setCacheMsg('准备中…');
    const ch = new MessageChannel();
    ch.port1.onmessage = (e: MessageEvent) => {
      const d = e.data || {};
      if (d.type === 'cache-progress') setCacheMsg(d.text || '');
      else if (d.type === 'cache-done') { setCacheBusy(false); setCacheMsg(d.ok ? '已缓存，可离线播放' : `缓存失败：${d.error || ''}`); }
    };
    navigator.serviceWorker.controller.postMessage({ action: 'cache-video', fileId: id, token }, [ch.port2]);
  };

  const retry = () => {
    if (pollTimer.current) window.clearTimeout(pollTimer.current);
    setShowRetry(false); setIsErr(false); setMsg('正在重试…'); start();
  };

  return (
    <div className="wrap">
      <header>
        <a id="back" href={token ? '/?token=' + encodeURIComponent(token) : '/'}>‹ 返回</a>
        <span className="title" id="title">{title}</span>
      </header>
      <div className="video-frame" style={{ display: showStage ? 'none' : 'flex' }}>
        <video ref={videoRef} id="v" controls playsInline controlsList="" preload="metadata" style={{ display: showStage ? 'none' : 'block' }} />
      </div>
      <div className="subbar" id="subbar">
        <span>字幕</span>
        <select id="subSel" value={subIndex} onChange={(e) => onSubChange(e.target.value)}>
          <option value={-1}>不显示</option>
          {subs.map((s) => <option key={s.index} value={s.index}>{s.name}{(s.score || 0) >= 1000 ? '  (同名)' : ''}</option>)}
        </select>
        <button id="cacheBtn" type="button" disabled={cacheBusy} onClick={cacheVideo}>缓存到本机</button>
        <span id="cacheMsg">{cacheMsg}</span>
      </div>
      <div className="stage" id="stage" style={{ display: showStage ? 'block' : 'none' }}>
        <div className="name" id="fname">{fname}</div>
        <div className={`msg ${isErr ? 'err' : ''}`} id="msg">{msg}</div>
        <div className="bar" id="bar" style={{ display: showBar ? 'block' : 'none' }}><i id="barFill" style={{ width: `${progress}%` }} /></div>
        {showRetry ? <div className="btn" id="retry" onClick={retry}>重新准备</div> : null}
      </div>
      <div className="status" id="status">{status}</div>
    </div>
  );
}

createRoot(document.getElementById('root')!).render(<StrictMode><PlayerPage /></StrictMode>);
