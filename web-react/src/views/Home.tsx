import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Empty, ProgressItem, StatsBlock } from '../ui/common';
import { fmtMs, num } from '../utils/covers';

export function HomeView() {
  const { setView, refreshKey, playerStatus: st, panelMode } = useApp();
  const [s, setS] = useState<any>({});
  const [cont, setCont] = useState<any[]>([]);
  const [loading, setLoading] = useState(true);

  // 统计与「继续观看」列表：手动刷新即拉；另外按 8 秒轮询自动刷新。
  // 后端守护每 poll_interval_sec=3 秒写一次进度，8 秒足以跟上且不会把 DB 查询打满。
  // 「正在播放」进度条走 store.playerStatus（3 秒轮询），不在这里重复拉 get_player_status。
  useEffect(() => {
    let alive = true;
    const load = (first: boolean) => {
      if (first) setLoading(true);
      Promise.all([call('get_stats'), call('get_continue_watching', 6)]).then(([a, b]) => {
        if (!alive) return;
        setS(a || {}); setCont(b || []); setLoading(false);
      }).catch(() => { if (alive) setLoading(false); });
    };
    load(true);
    if (panelMode) return () => { alive = false; };
    const t = window.setInterval(() => load(false), 8000);
    return () => { alive = false; window.clearInterval(t); };
  }, [refreshKey, panelMode]);

  const playing = st && st.available ? (
    <div className="card">
      <h3>正在播放</h3>
      <p className="hint">{st.title_cn || st.media_name} · {fmtMs(st.position_ms)} / {fmtMs(st.duration_ms)} ·
        {st.state === 'playing' ? '播放中' : st.state === 'paused' ? '已暂停' : '已停止'}
        {st.healthy ? <span className="badge green">进度回读正常</span> : <span className="badge amber">消息接口自检异常</span>}
      </p>
      <div className="bar"><span style={{ width: `${Math.min(100, num(st.percent))}%` }} /></div>
    </div>
  ) : (
    <div className="card"><h3>正在播放</h3>
      <p className="hint">PotPlayer 当前未运行。打开任意视频后，这里会实时显示进度，并自动写入历史。</p></div>
  );

  return (
    <>
      <StatsBlock s={s} />
      {playing}
      <div className="card">
        <div className="section-head"><h3>继续观看</h3>
          <button className="btn btn-sm" data-action="goto" onClick={() => setView('continue')}>查看全部</button></div>
        <div className="list">
          {cont.length ? cont.map((r, i) => <ProgressItem key={i} r={r} />)
            : loading ? <Empty text="正在加载…" sub="读取播放进度" />
              : <Empty text="还没有播放记录" sub="在下方导入列表或扫描视频目录后即可开始" />}
        </div>
      </div>
      <div className="card">
        <h3>快速开始</h3>
        <p className="hint">三步用起来：导入看过的作品 → 添加视频目录 → 从「继续观看」点开任意一集。</p>
        <div className="btn-row">
          <button className="btn btn-primary" data-action="goto" onClick={() => setView('import')}>导入看过的列表</button>
          <button className="btn" data-action="goto" onClick={() => setView('scan')}>添加视频目录</button>
        </div>
      </div>
    </>
  );
}
