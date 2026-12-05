import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Empty } from '../ui/common';

export function WebSearchView() {
  const [query, setQuery] = useState('');
  const [keyword, setKeyword] = useState('');
  const [items, setItems] = useState<any[]>([]);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [source, setSource] = useState('all');

  useEffect(() => {
    const input = document.getElementById('webSearchInput');
    input?.focus();
  }, []);

  const search = async () => {
    setKeyword(query.trim());
    const r = await call<any>('web_search', query.trim());
    setItems((r && r.items) || []);
    setErrors((r && r.errors) || {});
  };
  const webLink = (s: string) => { void call('open_url', s === 'agedm' ? 'https://www.agedm.org' : 'https://seeduck.cc'); };
  const shown = source === 'all' ? items : items.filter((it) => it.source === source);
  const sources: [string, string][] = [['all', '全部来源'], ['agedm', 'AGE动漫'], ['seeduck', 'Seeduck']];
  const errs = Object.entries(errors);

  return (
    <div className="card">
      <div className="section-head"><h3>网页搜索</h3><span className="badge blue">AGE动漫 + Seeduck</span></div>
      <p className="hint">直接检索两个站点的搜索结果，卡片上标明来源；点「打开网页」用系统默认浏览器打开详情页。
        站点改版或网络不通时，仍可用下面的站点按钮直接去站内搜索。</p>
      <div className="watched-toolbar">
        <input id="webSearchInput" className="input" value={query} onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => { if (e.key === 'Enter') void search(); }}
          placeholder="输入动漫名，回车搜索…" autoComplete="off" />
        <button className="btn btn-sm btn-primary" onClick={() => void search()}>搜索</button>
        <button className="btn btn-sm" onClick={() => webLink('agedm')}>去 AGE 搜索</button>
        <button className="btn btn-sm" onClick={() => webLink('seeduck')}>去 Seeduck 搜索</button>
      </div>
      <div className="btn-row">
        {sources.map(([id, label]) => (
          <button key={id} className={`btn btn-sm ${source === id ? 'btn-primary' : ''}`} onClick={() => setSource(id)}>{label}</button>
        ))}
      </div>
      <p className="hint">
        {keyword ? `关键词「${keyword}」 · ` : ''}{shown.length} 个结果
        {errs.length ? ' · ' + errs.map(([k, v]) => `${k === 'agedm' ? 'AGE' : 'Seeduck'}：${v}`).join('；') : ''}
      </p>
      <div>
        {shown.length ? (
          <div className="poster-grid">
            {shown.map((it, i) => (
              <div className="poster-card" key={i}>
                {it.cover
                  ? <img className="poster-art" src={it.cover} alt={it.title} loading="lazy" referrerPolicy="no-referrer" />
                  : <div className="poster-art poster-placeholder"><span>{(it.title || '?').slice(0, 2)}</span></div>}
                <div className="poster-body">
                  <div className="poster-title" title={it.title}>{it.title}</div>
                  <div className="poster-tags"><span className={`poster-tag ${it.source === 'seeduck' ? 'amber' : ''}`}>{it.source_label}</span></div>
                  {it.meta ? <div className="poster-meta">{it.meta}</div> : null}
                  <div className="poster-actions">
                    <button className="btn btn-sm btn-primary" onClick={() => void call('open_url', it.url)}>打开网页</button>
                  </div>
                </div>
              </div>
            ))}
          </div>
        ) : <Empty text={keyword ? '这个关键词没搜到结果' : '输入关键词开始搜索'} sub={keyword ? '换个写法试试，或直接点上面的站点按钮去站内搜索' : '同时检索 AGE动漫 与 Seeduck，结果标明来源'} />}
      </div>
    </div>
  );
}
