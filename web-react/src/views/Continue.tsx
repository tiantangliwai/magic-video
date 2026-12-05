import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty, ProgressItem } from '../ui/common';
import { shortDate } from '../utils/covers';

export function ContinueView() {
  const { refreshKey, refresh, toast, dialogs, playId, panelMode } = useApp();
  const [list, setList] = useState<any[]>([]);
  const [done, setDone] = useState<any[]>([]);

  // 进度由守护每 3 秒写入 DB；这里按 8 秒轮询自动刷新，不必等手动刷新。
  useEffect(() => {
    let alive = true;
    const load = () => {
      Promise.all([call('get_continue_watching', 100), call('get_completed', 20)]).then(([a, b]) => {
        if (!alive) return;
        setList(a || []); setDone(b || []);
      }).catch(() => {});
    };
    load();
    if (panelMode) return () => { alive = false; };
    const t = window.setInterval(load, 8000);
    return () => { alive = false; window.clearInterval(t); };
  }, [refreshKey, panelMode]);

  const reload = () => refresh();

  const markUnwatched = async (id: any) => {
    const r = await call('mark_unwatched', Number(id));
    if (r && r.ok) { toast('已标记未看'); reload(); }
  };
  const resetProgress = async (id: any) => {
    const r = await call('reset_progress', Number(id));
    if (r && r.ok) { toast('进度已重置'); reload(); }
  };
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
    else toast((r.errors && r.errors[0]) || '没有文件被删除', false);
    reload();
  };

  return (
    <>
      <div className="card">
        <h3>继续观看</h3>
        <p className="hint">点击「继续观看」会用 PotPlayer 从上次的位置打开，播放过程按设置页的间隔自动记录。
          某一集看完后，这里会换成<b>下一集</b>入口（点一下直接从头播），全剧看完才会消失。
          不想再看某条可点「移除」：只是从本列表隐藏（软删除），进度、断点与观看会话全部保留，再次播放会自动回来。</p>
        <div className="list">
          {list.length ? list.map((r, i) => <ProgressItem key={i} r={r} />)
            : <Empty text="暂无进行中的播放" sub="先扫描目录并播放一集试试" />}
        </div>
      </div>
      <div className="card">
        <h3>已看完（可纠错 / 可清理本地文件）</h3>
        <p className="hint">标错或想重看时点「标记未看」即可恢复；观看历史不会被删除。已看完的单集可人工把本地文件移入回收站，
          <b>观看进度、历史记录与看过的列表全部保留</b>。整部剧全部看完后，「剧集墙」和「媒体库 → 剧集展示」里会出现整部清理入口。</p>
        <div className="list">
          {done.length ? done.map((r, i) => {
            const single = r.display_title || r.filename;
            const work = String(r.work_title || '').trim();
            return (
              <div className="item" key={i}>
                <div className="thumb">✓</div>
                <div className="body">
                  {work && work !== single ? <div className="work-name">{work}</div> : null}
                  <div className="name">{single}{r.episode_no ? ` · 第 ${r.episode_no} 集` : ''}
                    {r.deleted_at ? <span className="badge amber">本地文件已移除</span> : null}
                  </div>
                  <div className="meta">{r.filename || ''} · 最近 {shortDate(r.last_played_at)}</div>
                </div>
                <div className="right"><div className="btn-row" style={{ justifyContent: 'flex-end' }}>
                  <Btn className="btn-primary" onClick={() => void markUnwatched(r.file_id)}>标记未看</Btn>
                  <Btn onClick={() => void resetProgress(r.file_id)}>重置进度</Btn>
                  {r.deleted_at ? null : <Btn className="btn-danger" title="把这一集的本地文件移入回收站" onClick={() => void deleteLocal(r.file_id)}>删除本地文件</Btn>}
                </div></div>
              </div>
            );
          }) : <Empty text="还没有已看完的条目" sub="进度达到设置页的阈值后会自动出现在这里" />}
        </div>
      </div>
    </>
  );
}
