import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty } from '../ui/common';

export function QuickSearchView() {
  const { setView, playId, playPath, toast } = useApp();
  const [keyword, setKeyword] = useState('');
  const [rows, setRows] = useState<any[]>([]);
  const [hint, setHint] = useState('');
  const [source, setSource] = useState('');
  const [cap, setCap] = useState<any>(null);

  useEffect(() => {
    call('everything_capabilities').then((c) => setCap(c || {})).catch(() => {});
  }, []);

  const search = async () => {
    if (!keyword.trim()) return;
    const r = await call<any>('everything_search', keyword, 200);
    setRows((r && r.rows) || []);
    setSource((r && r.source) || '');
    setHint((r && r.hint) || '');
  };

  const badge = cap && cap.es_available ? 'es.exe · 全盘检索'
    : cap && cap.http_configured ? 'Everything HTTP · 全盘检索'
      : '媒体库检索（降级）';

  return (
    <>
      <div className="card">
        <div className="section-head"><h3>全盘快搜（Everything）</h3><span className="badge blue" title={cap && cap.degraded ? cap.degraded_reason : ''}>{cap ? badge : '检测检索通道…'}</span></div>
        <p className="hint">按文件名关键词搜整台电脑的视频，结果可直接「播放 / 续播」。优先用 es.exe，其次 Everything 的 HTTP 服务；
          两者都没启用时<b>自动降级为媒体库检索</b>（只搜本软件已扫描的文件），功能始终可用。通道在「设置 → 全盘快搜」里配置。</p>
        <div className="watched-toolbar">
          <input className="input" value={keyword} onChange={(e) => setKeyword(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter') void search(); }}
            placeholder="输入文件名关键词，回车检索…" autoComplete="off" />
          <Btn className="btn-primary" onClick={() => void search()}>检索</Btn>
          <Btn disabled={cap && !cap.installed} onClick={() => void call('everything_open')}>打开 Everything</Btn>
          <Btn onClick={() => setView('settings')}>检索设置</Btn>
          <span className="hint">{hint ? `来源：${source} · ${hint}` : ''}</span>
        </div>
        <div className="list">
          {rows.length ? rows.slice(0, 200).map((r, i) => (
            <div className="item" key={i}>
              <div className="thumb">▶</div>
              <div className="body">
                <div className="name">{r.filename}</div>
                <div className="meta mono">{r.path}</div>
                <div className="meta">{r.in_library ? '已在媒体库' : '库外文件'}{r.title_cn ? ` · ${r.title_cn}` : ''}</div>
              </div>
              <div className="right"><div className="btn-row">
                {r.in_library
                  ? <Btn className="btn-primary" onClick={() => void playId(r.file_id)}>续播</Btn>
                  : <Btn className="btn-primary" onClick={() => void playPath(r.path)}>播放</Btn>}
              </div></div>
            </div>
          )) : <Empty text={keyword ? '没有结果' : '输入关键词开始检索'} sub={keyword ? '换个关键词试试，或确认 Everything 通道是否已启用' : '例如：进击的巨人 / Sono Bisque / .mkv'} />}
        </div>
      </div>
      {cap && cap.degraded ? (
        <div className="card">
          <div className="notice warn"><b>当前是「媒体库检索」，只搜本软件已扫描到的文件，不是整台电脑。</b><br />
            原因：{cap.degraded_reason || '未检测到 Everything 检索通道'}</div>
          <p className="hint">想恢复整机检索，二选一即可（Everything 以「服务模式 (-svc)」运行时 es.exe 连不上 IPC，
            需要启用 HTTP 服务；轻量版 Lite 不提供 HTTP 服务，请换正式版）：</p>
          <ol className="hint" style={{ margin: '4px 0 0 18px' }}>
            {(cap.http_enable_steps || []).map((s: string, i: number) => <li key={i}>{s}</li>)}
          </ol>
          <div className="btn-row" style={{ marginTop: 10 }}>
            <Btn className="btn-primary" onClick={() => setView('settings')}>去设置里启用</Btn>
            <Btn onClick={() => void call('everything_open')}>打开 Everything</Btn>
          </div>
        </div>
      ) : null}
    </>
  );
}
