import React, { useEffect, useRef, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { PosterGrid } from '../ui/common';
import { coverUris, num, refreshPosterCoverCard } from '../utils/covers';

export function PostersView() {
  const { refreshKey, refresh, posterColumns, setPosterColumns, toast } = useApp();
  const [keyword, setKeyword] = useState('');
  const [source, setSource] = useState('all');
  const [matchState, setMatchState] = useState('');
  const [mode, setMode] = useState<'work' | 'season'>('work');
  const [editMode, setEditMode] = useState(false);
  const [cards, setCards] = useState<any[]>([]);
  const [seasonCards, setSeasonCards] = useState<any[]>([]);
  const [covers, setCovers] = useState<Record<string, string>>({});
  const [metas, setMetas] = useState<Record<string, any>>({});
  const [loading, setLoading] = useState(true);
  const seq = useRef(0);

  useEffect(() => {
    const my = ++seq.current;
    setLoading(true);
    void (async () => {
      try {
        const data = await call<any>('get_poster_wall', { keyword, source, match_state: matchState });
        if (my !== seq.current) return;
        setCards(data.cards || []); setSeasonCards(data.season_cards || []);
        setCovers({}); setLoading(false);
        const keys = [...new Set((data.cards || []).map((c: any) => c.work_key).filter(Boolean))] as string[];
        const titles = Object.keys(data.covers || {});
        const jobs: Promise<any>[] = [];
        if (keys.length) jobs.push(call<any>('get_work_meta', keys.slice(0, 500))
          .then((m) => { if (my === seq.current) setMetas((m && m.items) || {}); }).catch(() => {}));
        if (titles.length) jobs.push(coverUris(titles, (partial) => {
          if (my === seq.current) setCovers(partial);
        }).then((got) => { if (my === seq.current) setCovers(got); }).catch(() => {}));
        await Promise.all(jobs);
      } catch (e: any) {
        if (my === seq.current) { toast(e.message || '剧集墙加载失败', false); setLoading(false); }
      }
    })();
  }, [keyword, source, matchState, refreshKey, toast]);

  const shown = mode === 'season' ? seasonCards : cards;
  const filtered = keyword.trim() ? shown.filter((c) => c.title.toLowerCase().includes(keyword.trim().toLowerCase())) : shown;
  const withMeta = filtered.map((c) => ({ ...c, meta: metas[c.work_key || c.group_id || c.title] || {} }));
  const unseen = filtered.filter((c) => (c.watch_state || 'none') === 'none').length;
  const unit = mode === 'season' ? '季' : '部作品';

  const opt = (v: string, l: string) => <option value={v}>{l}</option>;

  return (
    <div className="card">
      <div className="section-head"><h3>剧集墙</h3>
        <span className="badge blue">{loading ? '正在统计…' : `${filtered.length} ${unit} · 未看 ${unseen} · 已有封面 ${Object.keys(covers).length} 张`}</span></div>
      <p className="hint">按作品展示海报、季数与分集入口。默认合并本地作品与「看过的列表」里还没下载的作品；
        可用来源 / 状态筛选。<b>纯查看模式</b>只展示海报与「查看分集」，切到<b>编辑模式</b>才出现改名 / 评分 / 设定封面 / 清理按钮。
        点「查看分集」会带着作品名跳到媒体库，不用再手动输一次。封面的后台抓取与进度在左侧<b>「后台进程」</b>页。</p>
      <div className="watched-toolbar">
        <input className="input" value={keyword} onChange={(e) => setKeyword(e.target.value)} placeholder="搜索作品名…" autoComplete="off" />
        <select className="input poster-filter" value={source} onChange={(e) => setSource(e.target.value)} title="只看本地有文件的作品，或只看看过列表里还没下载的作品">
          {opt('all', '全部来源')}{opt('local', '本地有文件')}{opt('watched', '看过列表')}
        </select>
        <select className="input poster-filter" value={matchState} onChange={(e) => setMatchState(e.target.value)} title="按中文名匹配与封面状态筛选">
          {opt('', '全部状态')}{opt('matched', '已匹配中文')}{opt('unmatched', '未匹配中文')}{opt('progress', '有播放进度')}{opt('with_cover', '有封面')}{opt('no_cover', '没封面')}
        </select>
        <button className={`btn btn-sm ${mode === 'work' ? 'btn-primary' : ''}`} onClick={() => setMode('work')}>按作品</button>
        <button className={`btn btn-sm ${mode === 'season' ? 'btn-primary' : ''}`} onClick={() => setMode('season')}>按季</button>
        <button className={`btn btn-sm ${!editMode ? 'btn-primary' : ''}`} onClick={() => setEditMode(false)}>纯查看</button>
        <button className={`btn btn-sm ${editMode ? 'btn-primary' : ''}`} onClick={() => setEditMode(true)}>编辑模式</button>
        <select className="input poster-filter" value={posterColumns} onChange={(e) => setPosterColumns(Number(e.target.value), true)} title="一行展示几部作品">
          <option value={0}>每行：自动</option>{[3, 4, 5, 6, 7, 8, 9, 10].map((n) => <option key={n} value={n}>每行 {n} 张</option>)}
        </select>
      </div>
      {loading
        ? <div className="empty"><div className="big">正在加载剧集墙</div><div>读取媒体库分组…</div></div>
        : <PosterGrid cards={withMeta} covers={covers} editMode={editMode} onChanged={(name, coverOnly) => {
          // 设定 / 清除封面：只失效并重取这一张，整墙 DOM 与其余封面都不动。
          if (coverOnly && name) {
            void refreshPosterCoverCard(name, (t, uri) => setCovers((c) => ({ ...c, [t]: uri })));
          } else refresh();
        }} />}
    </div>
  );
}
