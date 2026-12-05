import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty } from '../ui/common';
import { fmtMs, shortDate, num } from '../utils/covers';

export function HistoryView() {
  const { refreshKey, refresh, dialogs, toast } = useApp();
  const [list, setList] = useState<any[]>([]);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    call('get_history', 200).then((r) => { if (alive) setList(r || []); }).catch(() => {});
    return () => { alive = false; };
  }, [refreshKey]);

  const reload = () => refresh();
  const toggleAll = (checked: boolean) => setPicked(checked ? new Set(list.map((r) => num(r.file_id))) : new Set());
  const togglePick = (id: number, checked: boolean) => setPicked((p) => {
    const n = new Set(p); if (checked) n.add(id); else n.delete(id); return n;
  });

  const del = async (r: any) => {
    const ok = await dialogs.confirm({
      title: '删除历史记录',
      message: `确认删除「${r.display_title || r.filename || '未知文件'}」的这次观看记录？`,
      note: '仅删除这一条会话，不影响播放进度、本地文件或看过的列表。软件不会自动删除任何观看记录。',
      confirmText: '删除记录',
    });
    if (!ok) return;
    await call('delete_history_session', num(r.id));
    toast('已删除'); reload();
  };

  const batch = async (mode: string) => {
    if (!picked.size) { toast('请先勾选要操作的记录', false); return; }
    setBusy(true);
    const r = await call<any>('batch_mark', [...picked], mode);
    setBusy(false);
    if (r && r.ok) { toast(`已处理 ${picked.size} 条`); setPicked(new Set()); reload(); }
    else toast((r && r.error) || '操作失败', false);
  };

  return (
    <div className="card">
      <h3>历史记录</h3>
      <p className="hint">共 {list.length} 部作品，每部只显示<b>最新一次</b>观看（旧会话原样保留在数据库里，只是不重复刷屏）。可人工删除单条记录；
        <b>软件不会自动删除任何观看记录</b>，删除一条会话也不会影响播放进度、本地文件或看过的列表。</p>
      {list.length ? (
        <div className="btn-row" style={{ margin: '0 0 12px', alignItems: 'center' }}>
          <label className="hint" style={{ display: 'flex', alignItems: 'center', gap: 6, margin: 0 }}>
            <input type="checkbox" checked={picked.size === list.length && list.length > 0}
              onChange={(e) => toggleAll(e.target.checked)} /> 全选</label>
          <Btn disabled={busy} onClick={() => void batch('watched')}>批量标记已看</Btn>
          <Btn disabled={busy} onClick={() => void batch('unwatched')}>批量标记未看</Btn>
          <Btn disabled={busy} onClick={() => void batch('reset')}>批量重置进度</Btn>
          <span className="hint" style={{ margin: 0 }}>{picked.size ? `已选 ${picked.size} 项` : '未选择'}</span>
        </div>
      ) : null}
      <div className="list">
        {list.length ? list.map((r, i) => (
          <div className="item" key={i}>
            <label style={{ display: 'flex', alignItems: 'center', padding: '0 6px 0 2px' }}>
              <input type="checkbox" className="history-pick" checked={picked.has(num(r.file_id))}
                onChange={(e) => togglePick(num(r.file_id), e.target.checked)} />
            </label>
            <div className="thumb">⌚</div>
            <div className="body">
              <div className="name">{r.display_title || r.filename || '未知文件'}{r.episode_no ? ` · 第 ${r.episode_no} 集` : ''}</div>
              <div className="meta">{shortDate(r.started_at)} → {shortDate(r.ended_at)}
                {r.path ? <span className="mono" title={r.path}> · {r.filename || ''}</span> : null}</div>
            </div>
            <div className="right">{fmtMs(r.from_ms)} → {fmtMs(r.to_ms)}<br /><span className="mono">最远 {fmtMs(r.max_ms)}</span>
              <div className="btn-row" style={{ justifyContent: 'flex-end', marginTop: 6 }}>
                <Btn className="btn-danger" onClick={() => void del(r)}>删除</Btn>
              </div>
            </div>
          </div>
        )) : <Empty text="还没有历史记录" sub="播放任意视频后会自动出现在这里" />}
      </div>
    </div>
  );
}
