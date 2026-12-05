import React, { useEffect, useMemo, useState } from 'react';
import { call } from '../bridge/api';
import { useApp, MATCH_LABEL } from '../state/store';
import { Badge, Btn, Empty, MetaTags, PosterCard } from '../ui/common';
import { coverUriMap, coverUris, num, shortDate } from '../utils/covers';

function rowKey(r: any) { return String((r && (r.title || r.title_cn)) || '').trim() || '(未命名)'; }
function metaKey(k: string) { return `watched::${String(k == null ? '' : k)}`; }
function fingerprint(rows: any[]) {
  return JSON.stringify((rows || []).map((r) => [r.id, r.title, r.title_cn, r.season_no,
    r.episode_from, r.episode_to, r.match_by, r.status, r.note, r.imported_at]));
}
function watchedTitles(rows: any[]) {
  return [...new Set((rows || []).flatMap((r) => [r.title, r.title_cn])
    .map((v) => String(v || '').trim()).filter(Boolean))] as string[];
}
function groupRows(rows: any[]) {
  const map = new Map<string, any>();
  rows.forEach((r) => {
    const k = rowKey(r);
    if (!map.has(k)) map.set(k, { key: k, title: r.title, cn: String(r.title_cn || '').trim(), seasons: new Set<number>(), rows: [] });
    const g = map.get(k)!;
    g.rows.push(r);
    if (r.season_no) g.seasons.add(Number(r.season_no));
  });
  return [...map.values()];
}

let cache: { data: any[] | null; folders: any; fp: string; foldersFp: string } =
  { data: null, folders: null, fp: '', foldersFp: '' };

export function WatchedView() {
  const { refreshKey, refresh, toast, dialogs } = useApp();
  const [rows, setRows] = useState<any[]>([]);
  const [folders, setFolders] = useState<Record<number, any>>({});
  const [keyword, setKeyword] = useState('');
  const [viewMode, setViewMode] = useState<'table' | 'cards'>('table');
  const [grouped, setGrouped] = useState(false);
  const [openGroups, setOpenGroups] = useState<Set<string>>(new Set());
  const [editing, setEditing] = useState<number>(0);
  const [editField, setEditField] = useState<'title' | 'season_no'>('title');
  const [covers, setCovers] = useState<Record<string, string>>({});
  const [metas, setMetas] = useState<Record<string, any>>({});
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    // 二次进入先上屏缓存
    if (!keyword && cache.data) {
      setRows(cache.data); setFolders(cache.folders || {});
      setCovers(coverUriMap(watchedTitles(cache.data)));
      setLoading(false);
    }
    void (async () => {
      call('sync_watched_auto').catch(() => null);
      const [data, folderData] = await Promise.all([
        call<any>('get_watched_list', 0),
        call<any>('watched_folders').catch(() => ({ folders: {} })),
      ]);
      if (!alive) return;
      const r = data || [];
      const f = (folderData && folderData.folders) || {};
      const fp = fingerprint(r), ffp = JSON.stringify(f);
      setRows(r); setFolders(f); setLoading(false);
      if (!cache.data || fp !== cache.fp || ffp !== cache.foldersFp) {
        cache = { data: r, folders: f, fp, foldersFp: ffp };
        setCovers(coverUriMap(watchedTitles(r)));
      }
      // 作品标注
      const keys = groupRows(r).map((g) => metaKey(g.key));
      if (keys.length) {
        call<any>('get_work_meta', keys).then((m) => { if (alive) setMetas((m && m.items) || {}); }).catch(() => {});
      }
      // 封面只在卡片墙请求
      if (viewMode === 'cards') {
        const titles = watchedTitles(r);
        if (titles.length) coverUris(titles, (p) => { if (alive) setCovers((c) => ({ ...c, ...p })); })
          .then((map) => { if (alive) setCovers(map); }).catch(() => {});
      }
    })();
    return () => { alive = false; };
  }, [refreshKey, viewMode]);

  const filtered = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    return kw ? rows.filter((r) => [r.title, r.title_cn, r.raw_text, r.note]
      .some((v) => String(v == null ? '' : v).toLowerCase().includes(kw))) : rows;
  }, [rows, keyword]);
  const groups = useMemo(() => groupRows(filtered), [filtered]);

  const saveEdit = async (rid: number, title: string, cn: string, season: string) => {
    const r = editField === 'season_no'
      ? await call<any>('set_watched_season', rid, season)
      : await call<any>('update_watched', rid, title, cn);
    if (!r.ok) { toast(r.error || '保存失败', false); return; }
    setRows((prev) => prev.map((x) => num(x.id) === rid ? r.row : x));
    setEditing(0);
    toast(editField === 'season_no' ? '季数已更新' : (r.learned ? '名称已更新，中文名已记住' : '名称已更新'));
    cache = { ...cache, data: rows.map((x) => num(x.id) === rid ? r.row : x) };
  };
  const del = async (id: any) => {
    const r = await call<any>('delete_watched', num(id));
    if (r && r.ok !== false) { setRows((prev) => prev.filter((x) => num(x.id) !== num(id))); cache.data = null; toast('已删除'); }
  };
  const syncFromHistory = async () => {
    const r = await call<any>('sync_watched_from_history');
    toast(r && r.added ? `已同步 ${r.added} 部作品` : '没有新的作品'); refresh();
  };
  const clean = async () => {
    const preview = await call<any>('clean_watched_list', true);
    const ok = await dialogs.confirm({
      title: '清洗脏数据', message: `${preview.message || '将修正旧版导入残留的脏标题与「- 完」垃圾行。'}`,
      danger: false, confirmText: '确认清洗',
    });
    if (!ok) return;
    await call('clean_watched_list', false);
    toast('清洗完成'); cache.data = null; refresh();
  };
  const rateWork = async (key: string, name: string) => {
    const cur = metas[key] || {};
    const rating = await dialogs.prompt({ title: '评分', message: `给「${name}」打分（0-5）`, value: cur.rating ? String(cur.rating) : '' });
    if (rating === null) return;
    const tags = await dialogs.prompt({ title: '标签', message: '标签（逗号分隔）', value: cur.tags || '' });
    if (tags === null) return;
    await call('save_work_meta', key, Number(rating) || 0, tags);
    setMetas((m) => ({ ...m, [key]: { rating: Number(rating) || 0, tags } })); toast('已保存');
  };
  const setCover = async (name: string) => {
    const chosen = await dialogs.cover({ title: name });
    if (!chosen) return;
    if (chosen.clear) { setCovers((c) => { const n = { ...c }; delete n[name]; return n; }); return; }
    const r = await call<any>('set_cover', name, chosen.data, chosen.srcType);
    if (r && r.ok) { toast('封面已更新'); setCovers((c) => ({ ...c, [name]: '' })); void coverUris([name]).then((m) => setCovers((c) => ({ ...c, ...m }))); }
  };
  const renameGroup = async (key: string, ids: number[]) => {
    const v = await dialogs.prompt({ title: '改名', message: '修改这部作品显示的名称（同一作品各季一起改）', value: key });
    if (v === null) return;
    for (const id of ids) await call('update_watched', id, v, v);
    cache.data = null; toast('名称已更新'); refresh();
  };
  const openFolder = async (id: any) => { await call('open_watched_folder', num(id)).catch(() => {}); };

  const count = (keyword ? `匹配 ${filtered.length} / 共 ${rows.length} 条` : `共 ${rows.length} 条`)
    + (viewMode === 'cards' || grouped ? ` · ${groups.length} 部作品` : '');

  return (
    <div className="card watched-card">
      <div className="section-head"><h3>看过的列表</h3><span className="badge blue">{loading ? '正在统计…' : count}</span></div>
      <p className="hint">你手动导入的已观看作品。<b>默认平铺表格</b>：一行一条、不按作品折叠，
        <b>双击作品名改名、双击「季」这一格改第几季</b>（留空表示未标注季），改完失焦或回车即保存；
        切到卡片墙后每部作品一张封面卡片、只显示一个作品名，导入原文始终保留。
        <b>能在扫描目录里匹配到对应作品时</b>，条目上会出现「打开文件夹」。</p>
      <div className="watched-toolbar">
        <input className="input" value={keyword} onChange={(e) => setKeyword(e.target.value)} placeholder="搜索作品名 / 中文名 / 导入原文 / 备注…" autoComplete="off" />
        <Btn onClick={() => setViewMode((m) => m === 'cards' ? 'table' : 'cards')}>{viewMode === 'cards' ? '切换为表格' : '切换为卡片墙'}</Btn>
        {viewMode === 'cards' ? null : <Btn onClick={() => setGrouped((g) => !g)}>{grouped ? '切换为平铺' : '按作品分组'}</Btn>}
        <Btn onClick={() => void syncFromHistory()} title="把播放记录里已看完的作品回补到本列表">从播放记录同步</Btn>
        <Btn onClick={() => void clean()} title="修正旧版导入残留的脏标题与「- 完」垃圾行">清洗脏数据</Btn>
        <Btn onClick={() => setKeyword('')}>清空搜索</Btn>
      </div>
      <div className="watched-cards" hidden={viewMode !== 'cards'}>
        {viewMode === 'cards' ? (groups.length ? (
          <div className="poster-grid">{groups.map((g, i) => {
            const cover = covers[g.key] || covers[g.title] || covers[g.cn] || '';
            const folderRow = g.rows.find((r: any) => folders[num(r.id)]) || g.rows[0];
            return (
              <div className="poster-card" data-title={g.key} key={i}>
                {cover ? <img className="poster-art" src={cover} alt={g.key} loading="lazy" />
                  : <div className="poster-art poster-placeholder"><span>{(g.key || '?').slice(0, 2)}</span></div>}
                <div className="poster-body">
                  <div className="poster-title" title={g.key}>{g.key}</div>
                  <div className="poster-meta">{g.rows.length} 条记录</div>
                  <div className="poster-tags">{g.seasons.size ? <span className="poster-tag">{g.seasons.size} 季</span> : null}
                    <MetaTags meta={metas[metaKey(g.key)] || {}} /></div>
                  <div className="poster-actions">
                    {folderRow && folders[num(folderRow.id)] ? <Btn onClick={() => void openFolder(folderRow.id)}>打开文件夹</Btn> : null}
                    <Btn onClick={() => void renameGroup(g.key, g.rows.map((r: any) => num(r.id)))}>改名</Btn>
                    <Btn onClick={() => void rateWork(metaKey(g.key), g.key)}>评分</Btn>
                    <Btn onClick={() => void setCover(g.key)}>设定封面</Btn>
                    <Btn onClick={() => setViewMode('table')}>查看条目</Btn>
                  </div>
                </div>
              </div>
            );
          })}</div>
        ) : <Empty text={keyword ? '没有匹配的作品' : '还没有导入'} sub={keyword ? '换个关键词，或点「清空搜索」' : '到「导入列表」粘贴你的动漫清单'} />) : null}
      </div>
      <div className="table-wrap" hidden={viewMode === 'cards'}>
        <table><thead><tr><th>作品名</th><th>匹配方式</th><th>季</th><th>集数范围</th><th>导入时间</th><th></th></tr></thead>
          <tbody>
            {!filtered.length ? <tr><td colSpan={6}><Empty text={keyword ? '没有匹配的作品' : '还没有导入'} sub={keyword ? '换个关键词，或点「清空搜索」' : '到「导入列表」粘贴你的动漫清单'} /></td></tr>
              : !grouped ? filtered.map((r, i) => (
                <WatchedRow key={i} r={r} editing={editing} editField={editField} folders={folders} metas={metas}
                  setEditing={setEditing} setEditField={setEditField} saveEdit={saveEdit} del={del}
                  openFolder={openFolder} rateWork={rateWork} setCover={setCover} />
              )) : groups.map((g, gi) => {
                const autoOpen = !!keyword && groups.length <= 12;
                const isOpen = autoOpen || openGroups.has(g.key) || g.rows.length === 1;
                const seasons = [...g.seasons].sort((a, b) => a - b);
                const summary = seasons.length ? `${seasons.length} 季（S${seasons.join(' / S')}）` : '未标注季';
                return (
                  <React.Fragment key={gi}>
                    <tr className="watched-group-row"><td colSpan={6}>
                      <button className="watched-group-toggle" onClick={() => setOpenGroups((o) => {
                        const n = new Set(o); if (isOpen) n.delete(g.key); else n.add(g.key); return n;
                      })}><span className="tree-caret">{isOpen ? '▾' : '▸'}</span>
                        <b>{g.label}</b><span className="watched-group-meta">{g.rows.length} 条 · {summary}</span></button>
                    </td></tr>
                    {isOpen ? g.rows.map((r: any, i: number) => (
                      <WatchedRow key={i} r={r} editing={editing} editField={editField} folders={folders} metas={metas}
                        setEditing={setEditing} setEditField={setEditField} saveEdit={saveEdit} del={del}
                        openFolder={openFolder} rateWork={rateWork} setCover={setCover} />
                    )) : null}
                  </React.Fragment>
                );
              })}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function WatchedRow({ r, editing, editField, folders, metas, setEditing, setEditField, saveEdit, del, openFolder, rateWork, setCover }: any) {
  const [title, setTitle] = useState(r.title || '');
  const [cn, setCn] = useState(r.title_cn || '');
  const [season, setSeason] = useState(r.season_no ? String(r.season_no) : '');
  useEffect(() => { setTitle(r.title || ''); setCn(r.title_cn || ''); setSeason(r.season_no ? String(r.season_no) : ''); }, [r]);
  const [label, tone] = MATCH_LABEL[r.match_by] || ['—', ''];
  if (num(editing) === num(r.id)) {
    const actions = <div className="watched-actions">
      <Btn className="btn-primary" onClick={() => void saveEdit(num(r.id), title, cn, season)}>保存</Btn>
      <Btn onClick={() => setEditing(0)}>取消</Btn>
    </div>;
    if (editField === 'season_no') return (
      <tr className="watched-edit">
        <td>{r.title}<input type="hidden" value={cn} /></td>
        <td><Badge tone={tone}>{label}</Badge></td>
        <td><input className="input" type="number" min={1} max={999} value={season} placeholder="留空=清空"
          onChange={(e) => setSeason(e.target.value)} autoFocus
          onKeyDown={(e) => { if (e.key === 'Enter') void saveEdit(num(r.id), title, cn, season); if (e.key === 'Escape') setEditing(0); }}
          onBlur={(e) => { if (!e.currentTarget.closest('tr')?.contains(e.relatedTarget as Node)) void saveEdit(num(r.id), title, cn, season); }} /></td>
        <td colSpan={2} className="hint">只改这一条的季数；留空表示未标注季，导入原文与集数不变。</td>
        <td>{actions}</td>
      </tr>
    );
    return (
      <tr className="watched-edit">
        <td><input className="input" value={title} onChange={(e) => setTitle(e.target.value)} autoFocus
          onKeyDown={(e) => { if (e.key === 'Enter') void saveEdit(num(r.id), title, cn, season); if (e.key === 'Escape') setEditing(0); }}
          onBlur={(e) => { if (!e.currentTarget.closest('tr')?.contains(e.relatedTarget as Node)) void saveEdit(num(r.id), title, cn, season); }} />
          <input type="hidden" value={cn} /></td>
        <td colSpan={4} className="hint">改名只影响这一条；导入原文与已记住的中文名保持不变。</td>
        <td>{actions}</td>
      </tr>
    );
  }
  const k = metaKey(rowKey(r));
  return (
    <tr>
      <td title="双击编辑" onDoubleClick={() => { setEditField('title'); setEditing(num(r.id)); }}>
        {r.title}{r.status === 'pending_review' ? <Badge tone="amber" title="导入时未匹配到中文名，可双击补上">待确认</Badge> : null}
      </td>
      <td><Badge tone={tone}>{label}</Badge></td>
      <td title="双击修改第几季" onDoubleClick={() => { setEditField('season_no'); setEditing(num(r.id)); }}>{r.season_no ? r.season_no : '—'}</td>
      <td>{r.episode_from ? `${r.episode_from}–${r.episode_to || r.episode_from}` : '—'}</td>
      <td>{shortDate(r.imported_at)}</td>
      <td><div className="watched-actions">
        {folders[num(r.id)] ? <Btn title="在文件资源管理器里打开这个作品所在的文件夹" onClick={() => void openFolder(r.id)}>打开文件夹</Btn> : null}
        <Btn onClick={() => { setEditField('title'); setEditing(num(r.id)); }}>改名</Btn>
        <Btn title="给这部作品打分、加标签（纯本地保存）" onClick={() => void rateWork(k, rowKey(r))}>评分</Btn>
        <Btn title="自动抓错图时，手动设定这张封面" onClick={() => void setCover(rowKey(r))}>设定封面</Btn>
        <Btn className="btn-danger" onClick={() => void del(r.id)}>删除</Btn>
      </div></td>
    </tr>
  );
}
