import React, { useEffect, useRef, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty, PosterGrid } from '../ui/common';
import { coverUris, num, fmtMs, shortDate, refreshPosterCoverCard } from '../utils/covers';

type FileState = {
  keyword: string; page: number; page_size: number; directory_id: number;
  match_state: string; sort: string; view_mode: string;
};

export function LibraryView({ mode }: { mode: 'library' | 'scan' }) {
  const app = useApp();
  const { refreshKey, refresh, toast, dialogs, playId, setView, pendingKeyword, clearPendingKeyword, posterColumns, panelMode } = app;
  const [s, setS] = useState<FileState>({
    keyword: '', page: 1, page_size: 200, directory_id: 0, match_state: '', sort: 'newest',
    view_mode: mode === 'scan' ? 'folder' : 'cards',
  });
  // 编辑模式只影响按钮显示，不参与取数指纹：切换时不能重查库、重拉封面。
  const [editMode, setEditMode] = useState(false);
  const [dirs, setDirs] = useState<any[]>([]);
  const [data, setData] = useState<any>(null);
  const [covers, setCovers] = useState<Record<string, string>>({});
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(true);
  const seq = useRef(0);

  useEffect(() => {
    if (pendingKeyword !== null) {
      setS((prev) => ({ ...prev, keyword: pendingKeyword, view_mode: 'series' }));
      clearPendingKeyword();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pendingKeyword]);

  useEffect(() => {
    let alive = true;
    call('get_directories').then((d) => { if (alive) setDirs(d || []); }).catch(() => {});
    return () => { alive = false; };
  }, [refreshKey]);

  const load = async (st: FileState) => {
    const my = ++seq.current;
    setLoading(true);
    const api = st.view_mode === 'flat' ? 'get_media_files_page'
      : st.view_mode === 'cards' ? 'get_poster_wall' : 'get_media_tree';
    try {
      const d = await call<any>(api, { ...st, mode: st.view_mode });
      if (my !== seq.current) return;
      setData(d);
      if (st.view_mode === 'cards') {
        const titles = Object.keys(d.covers || {});
        const tMap = await coverUris(titles, (partial) => { if (my === seq.current) setCovers(partial); });
        if (my === seq.current) setCovers(tMap);
      }
      if (st.keyword && d.groups) {
        const full = num(d.total) <= 120;
        const ns = new Set<string>(open);
        const walk = (node: any, depth: number) => {
          if (depth === 0 || full) ns.add(node.id);
          if (full) (node.children || []).forEach((c: any) => walk(c, depth + 1));
        };
        (d.groups || []).forEach((g: any) => walk(g, 0));
        setOpen(ns);
      }
    } catch (e: any) {
      if (my === seq.current) toast(e.message || '列表加载失败', false);
    }
    setLoading(false);
  };

  useEffect(() => { void load(s); /* eslint-disable-next-line */ }, [s, refreshKey]);

  const patch = (p: Partial<FileState>) => setS((prev) => ({ ...prev, ...p }));

  const deleteLocal = async (id: any) => {
    const preview = await call<any>('get_delete_candidates', [Number(id)], '');
    if (!preview.ok) { toast(preview.error || '无法准备删除清单', false); return; }
    const usable = (preview.files || []).filter((f: any) => f.deletable);
    if (!usable.length) { toast('没有可删除的本地文件'); return; }
    const ok = await dialogs.confirm({
      title: '删除本地视频文件',
      message: `以下 ${usable.length} 个文件将被移入 Windows 回收站，可从回收站恢复。观看进度、历史记录、看过的列表和媒体库记录会全部保留。`,
      items: usable.map((f: any) => f.path), confirmText: `移入回收站（${usable.length} 个）`,
    });
    if (!ok) return;
    const r = await call('delete_local_files', usable.map((f: any) => f.id), '');
    if (r.deleted) toast(`已移入回收站 ${r.deleted} 个文件 · 观看记录全部保留`, r.failed === 0);
    refresh();
  };
  const deleteSeries = async (node: string) => {
    const ok = await dialogs.confirm({
      title: '删除整部作品的本地文件',
      message: '这一部作品的全部本地文件将被移入回收站；观看进度、历史记录、看过的列表全部保留。',
      confirmText: '确认删除本地文件',
    });
    if (!ok) return;
    await call('delete_local_files', [], node);
    toast('已移入回收站'); refresh();
  };
  const renameWork = async (gid: string, name: string) => {
    const v = await dialogs.prompt({ title: '改名', message: '修改这部作品在软件里显示的名称', value: name });
    if (v === null) return;
    await call('rename_work', gid, v);
    toast('名称已更新'); refresh();
  };

  const titleHint = mode === 'scan'
    ? ['扫描结果 · 全部文件', '本次及历次扫描到的视频都会列在这里。默认按磁盘上的<b>目录结构</b>展示（扫描根目录 → 子目录 → 文件），可搜索、按目录或匹配状态筛选；也能切换成封面墙 / 剧集展示 / 平铺列表。点文件名即可调用 PotPlayer 播放。']
    : ['媒体库 · 按作品浏览', '默认是「封面墙」：每部作品一张封面卡片、只显示一个作品名；可随时切换成剧集展示（作品 → 季 → 集）、目录结构或平铺列表。搜索、筛选与点击播放四种视图都可用。默认<b>纯查看</b>，切到<b>编辑模式</b>才出现改名 / 删除文件 / 删除整部本地文件。'];

  return (
    <>
      {app.viewReturn && mode === 'library' ? (
        <div className="btn-row back-row" style={{ margin: '2px 0 10px' }}>
          <Btn onClick={() => { app.goBack(); }}>← 返回</Btn>
          <span className="hint">返回原页面；当前带搜索词「{s.keyword}」</span>
        </div>
      ) : null}
      <div className="card">
        <div className="section-head"><h3>{titleHint[0]}</h3>
          <span className="badge blue">{data ? num(data.total) : '正在统计…'}</span></div>
        <p className="hint" dangerouslySetInnerHTML={{ __html: titleHint[1] }} />
        <div className="file-toolbar">
          <input className="input" id="fileSearch" placeholder="搜索文件名 / 中文名 / 原名 / 路径…" value={s.keyword}
            onChange={(e) => patch({ keyword: e.target.value, page: 1 })} />
          <select className="input" value={s.directory_id} onChange={(e) => patch({ directory_id: Number(e.target.value), page: 1 })}>
            <option value={0}>全部目录</option>
            {dirs.map((d) => <option key={d.id} value={d.id}>{d.path}（{num(d.files)}）</option>)}
          </select>
          <select className="input" value={s.match_state} onChange={(e) => patch({ match_state: e.target.value, page: 1 })}>
            <Opt v="" l="全部状态" cur={s.match_state} /><Opt v="matched" l="已匹配中文" cur={s.match_state} />
            <Opt v="unmatched" l="未匹配中文" cur={s.match_state} /><Opt v="progress" l="有播放进度" cur={s.match_state} />
            <Opt v="with_cover" l="有封面" cur={s.match_state} /><Opt v="no_cover" l="没封面" cur={s.match_state} />
          </select>
          <select className="input" value={s.sort} onChange={(e) => patch({ sort: e.target.value })}>
            <Opt v="newest" l="最近扫描" cur={s.sort} /><Opt v="name" l="文件名" cur={s.sort} />
            <Opt v="cn" l="中文名" cur={s.sort} /><Opt v="size" l="文件体积" cur={s.sort} />
            <Opt v="progress" l="观看进度" cur={s.sort} />
          </select>
          <select className="input" value={s.page_size} onChange={(e) => patch({ page_size: Number(e.target.value), page: 1 })}>
            <Opt v={100} l="每页 100 条" cur={s.page_size} /><Opt v={200} l="每页 200 条" cur={s.page_size} />
            <Opt v={500} l="每页 500 条" cur={s.page_size} /><Opt v={0} l="一次显示全部" cur={s.page_size} />
          </select>
        </div>
        <div className="tree-toolbar">
          <span className="tree-toolbar-label">展示方式</span>
          <select className="input" value={s.view_mode} onChange={(e) => { setOpen(new Set()); patch({ view_mode: e.target.value }); }}>
            <Opt v="cards" l="封面墙（每部作品一张卡片）" cur={s.view_mode} />
            <Opt v="series" l="剧集展示（作品 → 季 → 集）" cur={s.view_mode} />
            <Opt v="folder" l="目录结构（扫描根目录 → 子目录）" cur={s.view_mode} />
            <Opt v="flat" l="平铺列表" cur={s.view_mode} />
          </select>
          <span className="hint" id="treeSummary">按剧集分组，展开季即可看到每一集</span>
          <Btn onClick={() => setOpen(new Set((data?.groups || []).map((g: any) => g.id)))}>展开全部分组</Btn>
          <Btn onClick={() => setOpen(new Set())}>全部折叠</Btn>
          <Btn className={!editMode ? 'btn-primary' : ''} onClick={() => setEditMode(false)}>纯查看</Btn>
          <Btn className={editMode ? 'btn-primary' : ''} onClick={() => setEditMode(true)}>编辑模式</Btn>
          <select className="input" value={posterColumns} onChange={(e) => app.setPosterColumns(Number(e.target.value), true)} title="封面墙一行展示几张">
            <Opt v={0} l="每行：自动" cur={posterColumns} />{[3, 4, 5, 6, 7, 8, 9, 10].map((n) => <Opt key={n} v={n} l={`每行 ${n} 张`} cur={posterColumns} />)}
          </select>
        </div>
        <div className="btn-row" style={{ marginBottom: 10 }}>
          <Btn onClick={() => void load(s)}>刷新列表</Btn>
          <Btn onClick={() => setView('scan')}>管理扫描目录</Btn>
        </div>
        <div className="pager-row"><Pager data={data} st={s} patch={patch} reload={() => void load(s)} mode={mode} /></div>
        <div className="list" id="fileListBox">
          {loading && !data ? <Empty text="正在加载文件列表" sub="默认每页 200 条" /> :
            s.view_mode === 'cards' ? (
              data?.cards?.length
                ? <PosterGrid cards={data.cards} covers={covers} editMode={editMode} onChanged={(name, coverOnly) => {
                  if (coverOnly && name) {
                    void refreshPosterCoverCard(name, (t, uri) => setCovers((c) => ({ ...c, [t]: uri })));
                  } else refresh();
                }} />
                : <Empty text="还没有作品卡片" sub="先扫描目录；封面可在「后台进程」页抓取" />
            ) : s.view_mode === 'flat' ? (
              data?.rows?.length ? data.rows.map((r: any, i: number) => (
                <FileRow key={i} r={r} editMode={editMode} playId={playId} deleteLocal={deleteLocal} toast={toast} />
              )) : <Empty text="没有符合条件的文件" sub="换个关键词，或把筛选条件改成「全部」" />
            ) : (
              data?.groups?.length ? data.groups.map((g: any) => (
                <TreeNode key={g.id} node={g} depth={0} open={open} setOpen={setOpen} editMode={editMode}
                  playId={playId} deleteLocal={deleteLocal} deleteSeries={deleteSeries} renameWork={renameWork} />
              )) : <Empty text="没有符合条件的文件" sub="换个关键词，或把筛选条件改成「全部」" />
            )}
        </div>
      </div>
    </>
  );
}

function Opt({ v, l, cur }: { v: any; l: string; cur: any }) {
  return <option value={v} selected={String(v) === String(cur)}>{l}</option>;
}

function Pager({ data, st, patch, reload, mode }: {
  data: any; st: FileState; patch: (p: Partial<FileState>) => void; reload: () => void; mode: string;
}) {
  if (!data) return null;
  if (st.view_mode === 'cards') return <span>封面墙 · <b>{num(data.shown || data.total)}</b> 部作品（一次最多 300 张卡片）</span>;
  if (st.view_mode !== 'flat') {
    const label = st.view_mode === 'folder' ? '目录结构' : '剧集展示';
    return <span>{label} · 当前筛选 <b>{num(data.total)}</b> 个文件 · <b>{num(data.group_count)}</b> 个分组</span>;
  }
  if (data.page_size <= 0) return <><span>已一次显示全部 <b>{num(data.total)}</b> 个文件</span>
    <Btn onClick={() => { patch({ page_size: 200 }); }}>回到分页</Btn></>;
  const prev = num(data.page) > 1, next = num(data.page) < num(data.pages);
  return <>
    <Btn disabled={!prev} onClick={() => { patch({ page: st.page - 1 }); }}>上一页</Btn>
    <span>第 <b>{num(data.page)}</b> / {num(data.pages)} 页 · 显示 {num(data.from)}–{num(data.to)} / {num(data.total)} 条</span>
    <Btn disabled={!next} onClick={() => { patch({ page: st.page + 1 }); }}>下一页</Btn>
    <input className="input pager-input" type="number" min={1} max={num(data.pages)} defaultValue={num(data.page)} id="filePageJump" />
    <Btn onClick={() => { const v = Number((document.getElementById('filePageJump') as HTMLInputElement)?.value); patch({ page: v }); }}>跳转</Btn>
    <Btn onClick={() => patch({ page_size: 0 })}>显示全部 {num(data.total_all)} 个</Btn>
  </>;
}

function FileRow({ r, editMode, playId, deleteLocal, toast }: {
  r: any; editMode: boolean; playId: (id: any, fromStart?: boolean) => void;
  deleteLocal: (id: any) => void; toast: (m: string, ok?: boolean) => void;
}) {
  const [label, tone] = r.match_by ? ({ ...(_m as any) }[r.match_by] || ['—', '']) : ['未匹配', 'amber'];
  const ep = r.episode_no ? ` · 第 ${r.episode_no} 集` : '';
  const pct = num(r.percent);
  return (
    <div className="item file-row">
      <button className="thumb thumb-btn" onClick={() => void playId(r.id)} title="用 PotPlayer 打开">▶</button>
      <div className="body">
        <div className="name">
          <button className="link-btn" onClick={() => void playId(r.id)} title="点击直接播放">{r.display_title || r.filename}</button>
          {ep}{r.title_cn ? <span className="badge green">已匹配中文</span> : null}
          <span className={`badge ${tone}`}>{label}</span>
          {num(r.completed) === 1 ? <span className="badge green">已看完</span> : null}
          {r.deleted_at ? <span className="badge amber">本地文件已移除</span> : null}
          {r.versions && r.versions.length > 1 ? (
            <><span className="badge">{r.versions.length} 个版本</span>
              <select className="input version-select" style={{ width: 'auto', fontSize: 11, padding: '2px 6px' }}
                onChange={(e) => toast('已切换播放版本')}>
                {r.versions.map((v: any) => <option key={v.file_id} value={v.file_id} selected={v.file_id === r.id}>{v.filename}</option>)}
              </select></>
          ) : null}
        </div>
        <div className="meta">{r.filename}</div>
        <div className="mono">{r.path}</div>
      </div>
      <div className="right">{pct ? `${pct.toFixed(0)}%<br>` : ''}
        <div className="btn-row" style={{ justifyContent: 'flex-end', marginTop: 6 }}>
          <Btn className="btn-primary" onClick={() => void playId(r.id)}>播放</Btn>
          <Btn onClick={() => void playId(r.id, true)}>从头播放</Btn>
          {editMode && num(r.completed) === 1 && !r.deleted_at
            ? <Btn className="btn-danger" title="把这一集的本地文件移入回收站，观看记录保留" onClick={() => void deleteLocal(r.id)}>删除文件</Btn> : null}
        </div>
      </div>
    </div>
  );
}

const _m = { builtin: ['离线词典', 'green'], local: ['本地词典', 'green'], online: ['在线匹配', 'green'], native: ['中文原名', 'blue'], user: ['手动指定', 'green'], base: ['主标题匹配', 'blue'], none: ['未匹配', 'amber'] };

function TreeNode({ node, depth, open, setOpen, editMode, playId, deleteLocal, deleteSeries, renameWork }: {
  node: any; depth: number; open: Set<string>; setOpen: (s: Set<string>) => void; editMode: boolean;
  playId: (id: any) => void; deleteLocal: (id: any) => void; deleteSeries: (id: string) => void;
  renameWork: (gid: string, name: string) => void;
}) {
  const isOpen = open.has(node.id);
  const icon = node.kind === 'series' ? '▣' : node.kind === 'season' ? '▤' : '▱';
  const toggle = () => { const n = new Set(open); if (isOpen) n.delete(node.id); else n.add(node.id); setOpen(n); };
  return (
    <div className={`tree-node tree-node-${node.kind}`} data-depth={depth}>
      <div className="tree-head">
        <button className="tree-caret" onClick={toggle} title="展开 / 折叠">{isOpen ? '▾' : '▸'}</button>
        <span className="tree-icon">{icon}</span>
        <span className="tree-label">{node.label}</span>
        <span className="tree-sub">{node.sub || ''}</span>
        {num(node.watched_count) ? <span className="badge green">已看 {num(node.watched_count)}</span> : null}
        {num(node.playing_count) ? <span className="badge amber">在看 {num(node.playing_count)}</span> : null}
        {node.kind === 'series' && node.all_done && num(node.removable_count) === 0 ? <span className="badge amber">本地文件已移除</span> : null}
        <span className="tree-actions">
          {editMode && node.kind === 'series' ? <Btn onClick={() => renameWork(node.id, node.label)}>改名</Btn> : null}
          {node.next_file_id ? <Btn onClick={() => void playId(node.next_file_id)}>{num(node.playing_count) ? '继续观看' : '播放下一集'}</Btn> : null}
          {editMode && node.kind === 'series' && node.all_done && num(node.removable_count) > 0
            ? <Btn className="btn-danger" title="把这部作品的全部本地文件移入回收站" onClick={() => void deleteSeries(node.id)}>删除整部本地文件</Btn> : null}
        </span>
      </div>
      {isOpen ? <div className="tree-children">
        {(node.children || []).map((c: any) => <TreeNode key={c.id} node={c} depth={depth + 1} open={open} setOpen={setOpen}
          editMode={editMode} playId={playId} deleteLocal={deleteLocal} deleteSeries={deleteSeries} renameWork={renameWork} />)}
        {node.files && node.files.length ? <div className="tree-leaf">{node.files.map((r: any, i: number) => (
          <FileRow key={i} r={r} editMode={editMode} playId={playId} deleteLocal={deleteLocal} toast={() => {}} />
        ))}</div> : null}
      </div> : null}
    </div>
  );
}
