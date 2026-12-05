import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn } from '../ui/common';
import { num } from '../utils/covers';

export function ProcessesView() {
  const { toast, setView, pwaServed, refreshKey } = useApp();
  const [st, setSt] = useState<any>({ daemon: {}, covers: {}, snapshot: {}, remote: {} });
  const [remote, setRemote] = useState({ port: '', bind: '', token: '' });
  const [snapResult, setSnapResult] = useState('');

  const load = async () => {
    try {
      const s = await call<any>('process_status');
      setSt({ daemon: s.daemon || {}, covers: s.covers || {}, snapshot: s.snapshot || {}, remote: s.remote || {} });
    } catch (_) { /* 保留上次显示 */ }
  };

  useEffect(() => {
    void load();
    void (async () => {
      try {
        const rs = await call<any>('get_settings');
        setRemote((r) => ({ ...r, port: rs.remote_port ? String(rs.remote_port) : r.port, bind: rs.remote_bind || r.bind }));
      } catch (_) {}
    })();
    const t = window.setInterval(() => void load(), 2000);
    return () => window.clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshKey]);

  const daemonAction = async (action: string) => {
    const r = await call<any>(action);
    toast(r && r.ok !== false ? '操作成功' : ((r && r.error) || '操作失败'), !!(r && r.ok !== false));
    void load();
  };
  const coverFetch = async (force: boolean) => {
    await call('start_cover_fetch', 0, force);
    toast('已开始抓取封面'); void load();
  };
  const coverCancel = async () => { await call('cancel_cover_fetch'); toast('已停止'); void load(); };
  const snapshot = async () => {
    const r = await call<any>('export_snapshot');
    setSnapResult(r && r.message ? r.message : '积累完成'); void load();
  };
  const remoteSave = async () => {
    const data: any = {};
    if (remote.port) data.remote_port = Number(remote.port);
    data.remote_bind = remote.bind;
    if (remote.token) data.remote_token = remote.token;
    await call('save_settings', data);
    setRemote((r) => ({ ...r, token: '' }));
    toast('配置已保存'); void load();
  };
  const remoteAction = async (action: string) => {
    const r = await call<any>(action);
    toast(r && r.ok !== false ? '操作成功' : ((r && r.error) || '操作失败'), !!(r && r.ok !== false));
    void load();
  };

  const d = st.daemon || {}, c = st.covers || {}, snap = st.snapshot || {}, rem = st.remote || {};
  const snapCounts = snap.counts || {};
  const wildcard = !rem.bind || rem.bind === '0.0.0.0' || rem.bind === '::';
  let host = wildcard ? (location.hostname || '127.0.0.1') : rem.bind;
  if (wildcard && host === '::') host = '::1';
  const urlHost = String(host).includes(':') && !String(host).startsWith('[') ? `[${host}]` : host;

  return (
    <div className="card">
      <div className="section-head"><h3>后台进程</h3><span className="badge blue">仅停留本页时刷新</span></div>
      <p className="hint">在这里启停后台记录守护、查看剧集图片缓存任务。抓取只在点按钮时执行一次，
        <b>不是定时任务</b>；关闭本页后任务仍在后台继续，回来即可看到最新进度。</p>
      <div className="proc-grid">
        <div className="card">
          <div className="section-head"><h3>后台记录守护</h3></div>
          <div className="proc-line"><span className="label">运行状态</span><span className="value">
            {d.running ? <><span className="dot" /> 运行中 · PID {d.pid || ''}</> : <><span className="dot gray" /> 未启动</>}
          </span></div>
          <div className="proc-line"><span className="label">自动启动</span><span className="value">{d.auto_start ? '开启（随软件自动启动）' : '关闭'}</span></div>
          <p className="proc-meta">负责轮询 PotPlayer 并写入观看历史与断点。关闭自动启动会立即停止守护；再次开启会立即补拉起。</p>
          <div className="btn-row">
            <Btn className="btn-primary" onClick={() => void daemonAction('start_daemon')}>启动</Btn>
            <Btn onClick={() => void daemonAction('stop_daemon')}>停止</Btn>
            <Btn onClick={() => void daemonAction('toggle_daemon_auto')}>{d.auto_start ? '关闭自动启动' : '开启自动启动'}</Btn>
          </div>
        </div>
        <div className="card">
          <div className="section-head"><h3>剧集图片缓存</h3></div>
          <div className="proc-line"><span className="label">任务状态</span><span className="value">
            {c.running ? `后台抓取中… ${num(c.done)} / ${num(c.total)}（成功 ${num(c.ok)} · 失败 ${num(c.failed)}）${c.current ? ` · 当前：${c.current}` : ''}`
              : `已缓存 ${num(c.cached)} 张封面${c.finished_at ? ` · 上次任务成功 ${num(c.ok)} / ${num(c.total)}` : ''}`}
          </span></div>
          <progress className="proc-bar" max={Math.max(1, num(c.total))} value={num(c.done)} style={{ display: c.running ? '' : 'none' }} />
          <div className="proc-meta">
            <div>{c.running ? `当前：${c.current || '准备中…'}${c.last_query ? ` · 关键词「${c.last_query}」` : ''}${c.last_hit ? ` · 命中「${c.last_hit}」` : ''}` : (c.last_query ? `上次关键词「${c.last_query}」` : '')}</div>
            <div>本次各源命中：<span>{Object.keys(c.source_hits || {}).length
              ? Object.entries(c.source_hits || {}).map(([k, v]) => `${k} ${v} 张`).join(' · ') : '尚无新增缓存'}</span></div>
            <div>缓存目录：<span className="mono">{st.cover_dir || '—'}</span></div>
          </div>
          <div className="btn-row" style={{ marginTop: 10 }}>
            <Btn className="btn-primary" disabled={!!c.running} onClick={() => void coverFetch(false)}>开始抓取</Btn>
            <Btn disabled={!!c.running} onClick={() => void coverFetch(true)}>强制重抓</Btn>
            <Btn disabled={!c.running} onClick={() => void coverCancel()}>停止</Btn>
            <Btn onClick={() => setView('posters')}>看剧集墙</Btn>
          </div>
          <p className="hint" style={{ marginTop: 8 }}>失败原因（最近 8 条，含实际使用的搜索关键词）</p>
          <div className="proc-fail">
            {(c.recent_failures || []).length
              ? c.recent_failures.map((f: any, i: number) => <div key={i}>{f.title} — {f.error}{f.query ? `（关键词 ${f.query}）` : ''}</div>)
              : <div>暂无失败记录</div>}
          </div>
        </div>
        <div className="card">
          <div className="section-head"><h3>Obsidian 积累快照</h3><span className="badge">手动</span></div>
          <div className="proc-line"><span className="label">上次积累</span><span className="value">{snap.generated_at ? `上次积累 ${snap.generated_at}` : '尚未积累'}</span></div>
          <div className="proc-line"><span className="label">内容</span><span className="value">{Object.keys(snapCounts).length
            ? `看过 ${num(snapCounts.watched_works)} 部 · 未看 ${num(snapCounts.unseen_works)} 部 · 图片 ${num(snapCounts.images)} 张 · 包 ${num(snap.total)} 个` : '—'}</span></div>
          <div className="proc-meta">
            <div>最近快照：<span className="mono">{snap.latest ? `${snap.latest.name}（${(num(snap.latest.size) / 1048576).toFixed(1)} MB · ${snap.latest.saved_at}）` : '—'}</span></div>
            <div>笔记目录：<span className="mono">{snap.notes || '—'}</span></div>
          </div>
          <div className="btn-row" style={{ marginTop: 10 }}>
            <Btn className="btn-primary" onClick={() => void snapshot()}>立即重新积累</Btn>
            <Btn onClick={() => void call('open_snapshot_notes')}>打开积累目录</Btn>
            <Btn onClick={() => setView('watched')}>去看过清单</Btn>
          </div>
          <div className="hint" style={{ marginTop: 8 }}>{snapResult}</div>
        </div>
        <div className="card">
          <div className="section-head"><h3>iPhone 远程服务</h3><span className="badge blue">PWA</span></div>
          <div className="proc-line"><span className="label">运行状态</span><span className="value">
            {rem.running ? <><span className="dot" /> 运行中 · PID {rem.pid || ''}{rem.listening ? ' · 端口已监听' : ''}</> : <><span className="dot gray" /> 未启动</>}
          </span></div>
          <div className="proc-line"><span className="label">访问地址</span><span className="value mono">
            {rem.running && rem.listening ? `http://${urlHost}:${rem.port}/?token=在手机端输入` : (rem.token_set ? '启动后显示访问地址' : '请先设置访问口令')}
          </span></div>
          <div className="proc-line"><span className="label">访问口令</span><span className="value">{rem.token_set ? '已设置（******** 表示保留原值）' : '未设置'}</span></div>
          {pwaServed ? null : <>
            <div className="field" style={{ marginTop: 10 }}><label>端口 / 绑定地址</label>
              <div className="field-inline">
                <input className="input" type="number" min={1} max={65535} placeholder="8766" style={{ flex: '0 0 90px' }}
                  value={remote.port} onChange={(e) => setRemote((r) => ({ ...r, port: e.target.value }))} />
                <input className="input" type="text" placeholder="0.0.0.0 或 ::" style={{ flex: '1 1 0' }}
                  value={remote.bind} onChange={(e) => setRemote((r) => ({ ...r, bind: e.target.value }))} />
              </div>
              <div className="tip">默认 127.0.0.1 仅本机；手机要访问填 0.0.0.0 或 ::。改完先点「保存配置」。</div>
            </div>
            <div className="field"><label>访问口令</label>
              <input className="input" type="password" placeholder={rem.token_set ? '已设置，留空保留原值' : '留空表示不修改'}
                value={remote.token} onChange={(e) => setRemote((r) => ({ ...r, token: e.target.value }))} autoComplete="new-password" />
            </div>
            <div className="btn-row" style={{ marginTop: 4 }}>
              <Btn onClick={() => void remoteSave()}>保存配置</Btn>
              <Btn className="btn-primary" disabled={!!rem.running} onClick={() => void remoteAction('start_remote')}>启动</Btn>
              <Btn disabled={!rem.running} onClick={() => void remoteAction('stop_remote')}>停止</Btn>
            </div>
          </>}
          <p className="hint" style={{ marginTop: 8 }}>独立进程，不随软件启动。启动后 iPhone Safari 打开访问地址 → 分享 →「添加到主屏幕」；首次打开需输入访问口令。<b>请勿把端口映射到公网</b>。</p>
        </div>
      </div>
    </div>
  );
}
