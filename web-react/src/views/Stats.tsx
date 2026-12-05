import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Empty } from '../ui/common';
import { num, shortDate } from '../utils/covers';

export function StatsView() {
  const { refreshKey } = useApp();
  const [days, setDays] = useState(30);
  const [month, setMonth] = useState('');
  const [data, setData] = useState<any>({});
  const [cal, setCal] = useState<any>({});

  useEffect(() => {
    let alive = true;
    Promise.all([call('get_watch_stats', days), call('get_watch_calendar', month)]).then(([d, c]) => {
      if (!alive) return;
      setData(d || {}); setCal(c || {});
      if (!month && c && c.month) setMonth(c.month);
    }).catch(() => {});
    return () => { alive = false; };
  }, [days, month, refreshKey]);

  const shiftMonth = async (step: number) => {
    if (!month) return;
    const [y, m] = month.split('-').map(Number);
    const d = new Date(y, m - 1 + step, 1);
    const next = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`;
    setMonth(next);
  };

  return (
    <>
      <div className="card">
        <div className="section-head"><h3>观影报告</h3><span className="badge blue">近 {days} 天</span></div>
        <div className="watched-toolbar">
          {[7, 30, 90].map((d) => (
            <button key={d} className={`btn btn-sm ${days === d ? 'btn-primary' : ''}`} onClick={() => setDays(d)}>近 {d} 天</button>
          ))}
          <button className="btn btn-sm" onClick={() => { setDays((x) => x + 0); }}>刷新</button>
        </div>
        <StatsBody data={data} />
      </div>
      <div className="card">
        <h3>观看日历</h3>
        <p className="hint">颜色越深表示那天看得越多；悬停可看具体分钟数与看的是哪部。</p>
        <div className="cal-month">
          <button className="btn btn-sm" onClick={() => void shiftMonth(-1)}>上一月</button>
          <b>{cal.month || ''}</b>
          <button className="btn btn-sm" onClick={() => void shiftMonth(1)}>下一月</button>
          <span className="hint" style={{ margin: 0 }}>本月共 {num(cal.total_minutes)} 分钟
            {num(cal.estimated_sessions) ? `（含 ${num(cal.estimated_sessions)} 次估算）` : ''}</span>
        </div>
        <div className="cal-grid"><CalendarGrid cal={cal} /></div>
      </div>
    </>
  );
}

function StatsBody({ data }: { data: any }) {
  const totals = data.totals || {}, comp = data.completion || {};
  const est = num(totals.estimated_sessions);
  const daily = data.daily || [];
  const max = Math.max(1, ...daily.map((d: any) => num(d.minutes)));
  return (
    <>
      <div className="stats">
        <div className="stat"><span>有效时长</span><b>{num(totals.minutes)} 分钟</b>
          <small>{num(totals.hours)} 小时{est ? ` · 含 ${est} 次估算` : ''}</small></div>
        <div className="stat"><span>有看片的天数</span><b>{num(totals.active_days)} 天</b>
          <small>近 {num(totals.span_days)} 天</small></div>
        <div className="stat"><span>日均（按有看的天）</span><b>{num(totals.avg_minutes_per_active_day)} 分钟</b>
          <small>共 {num(totals.sessions)} 次会话</small></div>
        <div className="stat"><span>完成率</span><b>{num(comp.rate)}%</b>
          <small>{num(comp.completed)} / {num(comp.files)} 个文件</small></div>
      </div>
      <h3 style={{ marginTop: 18 }}>每日时长</h3>
      {daily.length ? (
        <div className="stat-bars">
          {daily.map((d: any, i: number) => {
            const h = Math.max(2, Math.round((num(d.minutes) / max) * 100));
            const title = `${d.date} · ${d.minutes} 分钟 · ${d.sessions} 次${num(d.estimated) ? ` · 含 ${d.estimated} 次估算` : ''}`;
            return (
              <div className="stat-bar" title={title} key={i}>
                <div className="stat-bar-fill" style={{ height: `${h}%` }} />
                <span className="stat-bar-label">{Number(String(d.date).slice(8))}{num(d.estimated) ? <em style={{ fontSize: 9, fontStyle: 'normal', opacity: .7 }}>估</em> : null}</span>
              </div>
            );
          })}
        </div>
      ) : <Empty text="这段时间没有观看记录" sub="去看几集，这里就会有数据" />}
      <h3 style={{ marginTop: 18 }}>看得最多的作品</h3>
      {(data.by_work || []).length ? (
        <div className="list">
          {data.by_work.map((w: any, i: number) => (
            <div className="item" key={i}>
              <div className="thumb">{i + 1}</div>
              <div className="body"><div className="name">{w.title}</div>
                <div className="meta">{num(w.files)} 个文件 · {num(w.sessions)} 次会话 · 最近 {shortDate(w.last_at) || '—'}</div></div>
              <div className="right"><b>{num(w.minutes)}</b> 分钟{num(w.estimated) ? <span className="badge amber">估</span> : null}</div>
            </div>
          ))}
        </div>
      ) : <Empty text="还没有足够的数据" sub="看几集之后这里会按作品汇总" />}
      <p className="hint" style={{ marginTop: 10 }}>{data.note || ''}</p>
    </>
  );
}

function CalendarGrid({ cal }: { cal: any }) {
  if (!cal || !cal.days) return null;
  const [y, m] = String(cal.month || '').split('-').map(Number);
  if (!y || !m) return null;
  const first = new Date(y, m - 1, 1);
  const daysInMonth = new Date(y, m, 0).getDate();
  const lead = (first.getDay() + 6) % 7;
  const byDay: Record<number, any> = {};
  (cal.days || []).forEach((d: any) => { byDay[num(d.day)] = d; });
  const maxMin = Math.max(1, ...(cal.days || []).map((d: any) => num(d.minutes)));
  const heads = ['一', '二', '三', '四', '五', '六', '日'].map((h) => <div className="cal-head" key={h}>{h}</div>);
  const cells: React.ReactNode[] = [];
  for (let i = 0; i < lead; i++) cells.push(<div className="cal-cell is-empty" key={`e${i}`} />);
  for (let day = 1; day <= daysInMonth; day++) {
    const hit = byDay[day];
    const level = hit ? Math.min(4, Math.ceil((num(hit.minutes) / maxMin) * 4)) : 0;
    const title = hit ? `${hit.date} · ${hit.minutes} 分钟 · ${hit.top_title || ''}${num(hit.estimated) ? ' · 含估算' : ''}`
      : `${cal.month}-${String(day).padStart(2, '0')} 无记录`;
    cells.push(
      <div className={`cal-cell${level ? ` lv${level}` : ''}`} title={title} key={day}>
        <span>{day}</span>{hit ? <b>{num(hit.estimated) ? '~' : ''}{Math.round(num(hit.minutes))}</b> : null}
      </div>
    );
  }
  return <>{heads}{cells}</>;
}
