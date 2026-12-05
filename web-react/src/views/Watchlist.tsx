import React, { useEffect, useMemo, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty } from '../ui/common';
import { num } from '../utils/covers';

function fingerprint(d: any) {
  return JSON.stringify([d && d.items, num(d && d.downloaded), num(d && d.pending), num(d && d.matched)]);
}
let cache: { data: any; fp: string } = { data: null, fp: '' };

export function WatchlistView() {
  const { refreshKey, toast, dialogs, playId, setView } = useApp();
  const [items, setItems] = useState<any[]>([]);
  const [keyword, setKeyword] = useState('');
  const [open, setOpen] = useState<Set<number>>(new Set());
  const [stats, setStats] = useState({ downloaded: 0, pending: 0, matched: 0 });
  const [newTitle, setNewTitle] = useState('');
  const [importOpen, setImportOpen] = useState(false);
  const [importText, setImportText] = useState('');
  const [importHint, setImportHint] = useState('');
  const [loading, setLoading] = useState(true);

  const load = async (kw: string) => {
    const data = await call<any>('get_watchlist', kw);
    if (!kw && cache.data && fingerprint(data) === cache.fp) return;
    if (!kw) cache = { data, fp: fingerprint(data) };
    setItems(data.items || []);
    setStats({ downloaded: num(data.downloaded), pending: num(data.pending), matched: num(data.matched) });
    setLoading(false);
  };

  useEffect(() => {
    if (!keyword && cache.data) {
      const d = cache.data;
      setItems(d.items || []);
      setStats({ downloaded: num(d.downloaded), pending: num(d.pending), matched: num(d.matched) });
      setLoading(false);
      void load(keyword);
      return;
    }
    void load(keyword);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshKey]);

  const reload = () => { cache.data = null; void load(keyword); };
  const filtered = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    return items.filter((r) => !kw || r.title.toLowerCase().includes(kw));
  }, [items, keyword]);
  const downloaded = filtered.filter((r) => num(r.downloaded) === 1);
  const pending = filtered.filter((r) => num(r.downloaded) === 0);

  const add = async () => {
    if (!newTitle.trim()) return;
    const r = await call<any>('watchlist_add', newTitle.trim(), false);
    if (r && r.ok !== false) { setNewTitle(''); toast('已新增'); reload(); }
  };
  const op = async (action: string, id: any, arg?: any) => {
    await call(action, id, arg); reload();
  };
  const toggle = async (r: any) => { await call('watchlist_set_downloaded', r.id, !num(r.downloaded)); reload(); };
  const remove = async (r: any) => {
    const ok = await dialogs.confirm({ title: '从追剧列表移除', message: `确认移除「${r.title}」？`, danger: false, confirmText: '移除' });
    if (!ok) return;
    await call('watchlist_remove', r.id); toast('已移除'); reload();
  };
  const doPreview = async () => {
    const r = await call<any>('watchlist_preview', importText);
    setImportHint(r && r.hint ? r.hint : '预览完成，可确认入库');
  };
  const doImport = async (replace: boolean) => {
    if (replace) {
      const ok = await dialogs.confirm({ title: '清空并重建', message: '这将清空当前追剧清单并按粘贴内容重建，确认继续？', confirmText: '清空并重建' });
      if (!ok) return;
    }
    const r = await call<any>('watchlist_import', importText, replace);
    if (r && r.ok !== false) { toast(`已导入 ${num(r.added)} 条`); setImportOpen(false); reload(); }
    else toast((r && r.error) || '导入失败', false);
  };

  const renderRow = (r: any, i: number) => {
    const isOpen = open.has(r.id);
    const matched = num(r.match_count) > 0;
    return (
      <div className="wl-row" key={r.id}>
        <span className="wl-idx">{i}</span>
        <div className="wl-main">
          <div className="wl-title">{r.title}</div>
          <div className="wl-sub"><span className={`wl-match ${matched ? '' : 'none'}`}>{matched ? `本地 ${num(r.match_count)} 个文件` : '未匹配到文件'}</span>
            {r.search_keyword ? <span className="mono"> · 搜索词 {r.search_keyword}</span> : null}</div>
          {isOpen && (r.files || []).length ? <div className="wl-files">
            {r.files.map((f: any, fi: number) => <div className="wl-file" key={fi}>
              <span className="mono" title={f.path}>{f.filename}</span>
              {f.completed ? <span className="badge green">已看完</span> : null}
              <Btn onClick={() => void playId(f.id)}>播放</Btn>
            </div>)}
            {num(r.match_count) > (r.files || []).length ? <div className="hint">还有 {num(r.match_count) - (r.files || []).length} 个文件，点「媒体库搜索」看全部</div> : null}
          </div> : null}
        </div>
        <div className="wl-ops">
          <Btn className="btn-icon" title="置顶（移到同栏最上面）" onClick={() => void op('watchlist_top', r.id)}>⇈</Btn>
          <Btn className="btn-icon" title="上移" onClick={() => void op('watchlist_move', r.id, -1)}>↑</Btn>
          <Btn className="btn-icon" title="下移" onClick={() => void op('watchlist_move', r.id, 1)}>↓</Btn>
          <Btn onClick={() => void toggle(r)}>{num(r.downloaded) ? '移回未下载' : '标记已下载'}</Btn>
          {matched ? <>
            <Btn onClick={() => setOpen((o) => { const n = new Set(o); if (isOpen) n.delete(r.id); else n.add(r.id); return n; })}>{isOpen ? '收起' : '本地文件'}</Btn>
            <Btn onClick={() => setView('library', { keyword: r.search_keyword || r.title })}>媒体库搜索</Btn>
          </> : null}
          <Btn className="btn-danger btn-icon" title="从追剧列表移除" onClick={() => void remove(r)}>×</Btn>
        </div>
      </div>
    );
  };

  return (
    <div className="card">
      <div className="section-head"><h3>追剧列表</h3>
        <span className="badge blue">{loading ? '正在统计…' : `已下载 ${stats.downloaded} · 未下载 ${stats.pending} · 已匹配本地 ${stats.matched}`}</span></div>
      <p className="hint">按你粘贴的书写顺序展示，↑ / ↓ 逐条调整，⇈ 一下移到同栏最上面；
        「标记已下载 / 移回未下载」只在两栏间移动，不删除、不改顺序。
        扫描到的本地剧集会显示匹配数，可就地展开点播，或带着搜索词跳到媒体库。</p>
      <div className="watched-toolbar">
        <input className="input" value={keyword} onChange={(e) => setKeyword(e.target.value)} placeholder="搜索清单…" autoComplete="off" />
        <input className="input" value={newTitle} onChange={(e) => setNewTitle(e.target.value)}
          onKeyDown={(e) => { if (e.key === 'Enter') void add(); }} placeholder="新增一条作品名…" autoComplete="off" />
        <Btn onClick={() => void add()}>新增到未下载</Btn>
        <Btn className="btn-primary" onClick={() => setImportOpen((v) => !v)}>导入清单</Btn>
      </div>
      {importOpen ? <div style={{ marginTop: 10 }}>
        <p className="hint">粘贴含「已下载：」与「未下载：」两段的文本；先预览再入库，默认跳过已存在的条目。</p>
        <textarea className="input wl-import" value={importText} onChange={(e) => setImportText(e.target.value)}
          placeholder={'已下载：\n作品 A\n作品 B\n未下载：\n作品 C'} />
        <div className="btn-row" style={{ marginTop: 8 }}>
          <Btn onClick={() => void doPreview()}>预览</Btn>
          <Btn className="btn-primary" onClick={() => void doImport(false)}>确认入库（追加）</Btn>
          <Btn className="btn-danger" onClick={() => void doImport(true)}>清空并重建</Btn>
          <span className="hint">{importHint}</span>
        </div>
      </div> : null}
      <div className="watchlist-cols" style={{ marginTop: 14 }}>
        <div className="card"><div className="section-head"><h3>已下载</h3><span className="badge green">本地可播</span></div>
          <div className="wl-scroll list">
            {downloaded.length ? downloaded.map(renderRow) : <Empty text="已下载清单为空" sub="把条目从未下载转过来，或导入一份清单" />}
          </div></div>
        <div className="card"><div className="section-head"><h3>未下载</h3><span className="badge amber">待补</span></div>
          <div className="wl-scroll list">
            {pending.length ? pending.map(renderRow) : <Empty text="未下载清单为空" sub="点上方「导入清单」粘贴文本" />}
          </div></div>
      </div>
    </div>
  );
}
