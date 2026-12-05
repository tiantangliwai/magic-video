// 共享 React 组件：替代原 engine.js 里返回 HTML 字符串的 template 函数。
import React from 'react';
import { call } from '../bridge/api';
import { coverUriMap, num, shortDate, fmtMs } from '../utils/covers';
import { MATCH_LABEL } from '../state/store';
import { useApp } from '../state/store';

export function Empty({ text, sub }: { text: string; sub?: string }) {
  return <div className="empty"><div className="big">{text}</div><div>{sub || ''}</div></div>;
}

export function Badge({ tone, children, title }: { tone?: string; children?: React.ReactNode; title?: string }) {
  return <span className={`badge ${tone || ''}`} title={title}>{children}</span>;
}

export function Btn({ action, children, className = '', ...rest }: {
  action?: string; children?: React.ReactNode; className?: string;
  [k: string]: any;
}) {
  return <button className={`btn btn-sm ${className}`} data-action={action} {...rest}>{children}</button>;
}

export function Switch({ on, label, desc, onToggle }: {
  on: boolean; label: string; desc: string; onToggle: (v: boolean) => void;
}) {
  return (
    <div className="switch-row">
      <div><div>{label}</div><div className="desc">{desc}</div></div>
      <button className={`switch ${on ? 'on' : ''}`} onClick={() => onToggle(!on)} aria-pressed={on} />
    </div>
  );
}

export function Field({ label, tip, children }: { label: string; tip?: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="field">
      <label>{label}</label>{children}
      {tip ? <div className="tip">{tip}</div> : null}
    </div>
  );
}

export function MetaTags({ meta }: { meta: any }) {
  const stars = meta && meta.rating
    ? <span className="poster-tag" title="我的评分">★ {num(meta.rating)}</span> : null;
  const tags = String((meta && meta.tags) || '').split(',').filter(Boolean).slice(0, 3)
    .map((t, i) => <span className="poster-tag" key={i}>{t}</span>);
  return <>{stars}{tags}</>;
}

export function StatsBlock({ s }: { s: any }) {
  const items: [string, any][] = [
    ['媒体库文件', s.files], ['导入的已看作品', s.watched],
    ['正在追的进度', s.in_progress], ['观看记录', s.sessions],
  ];
  return (
    <div className="stats">
      {items.map(([label, value]) => (
        <div className="stat" key={label}><div className="label">{label}</div><div className="value">{num(value)}</div></div>
      ))}
    </div>
  );
}

// 继续观看 / 总览里的进度条目
export function ProgressItem({ r, actions = true }: { r: any; actions?: boolean }) {
  const { playId, dialogs, toast, refresh } = useApp();
  const name = r.display_title || r.title_guess || r.filename || '未知文件';
  const work = String(r.work_title || '').trim();
  const follow = !!r.after_completed;
  const ep = follow
    ? ` · 接第 ${num(r.from_episode)} 集 → 第 ${num(r.episode_no)} 集`
    : (r.episode_no ? ` · 第 ${r.episode_no} 集` : '');
  const season = r.season_no ? ` · 第 ${r.season_no} 季` : '';
  const pct = Math.min(100, Math.max(0, num(r.percent)));
  const done = num(r.completed) === 1;
  const markWatched = async () => {
    const x = await call('mark_watched', Number(r.file_id))
    if (x && x.ok) { toast('已标记已看'); refresh(); }
  };
  const dismiss = async () => {
    await call('dismiss_continue_watching', Number(follow && r.from_file_id ? r.from_file_id : r.file_id));
    refresh();
  };
  return (
    <div className="item">
      <div className="thumb">▶</div>
      <div className="body">
        {work && work !== name ? <div className="work-name">{work}</div> : null}
        <div className="name">{name}{ep}{season}
          {follow ? <Badge tone="amber">下一集</Badge> : (done ? <Badge tone="green">已看完</Badge> : <Badge tone="blue">在看</Badge>)}
        </div>
        <div className="meta">{r.filename || ''}</div>
        <div className={`bar ${done ? 'done' : ''}`}><span style={{ width: `${pct}%` }} /></div>
        <div className="meta">{fmtMs(r.position_ms)} / {fmtMs(r.duration_ms)} · {pct.toFixed(0)}% · 最近 {shortDate(r.last_played_at)}</div>
      </div>
      {actions ? <div className="right"><div className="btn-row">
        <Btn className="btn-primary" action="play" onClick={() => void playId(r.file_id)}>{follow ? '播放下一集' : '继续观看'}</Btn>
        <Btn action="play-start" onClick={() => void playId(r.file_id, true)}>从头播放</Btn>
        <Btn action="mark-watched" onClick={() => void markWatched()}>标记已看</Btn>
        <Btn action="dismiss-continue" title="从继续观看移除（软删除：进度与观看记录全部保留，再次播放会自动回来）" onClick={() => void dismiss()}>移除</Btn>
      </div></div> : null}
    </div>
  );
}

export function PosterCard({ card, cover, editMode, onChanged }: {
  card: any; cover?: string; editMode?: boolean;
  onChanged?: (title?: string, coverOnly?: boolean) => void;
}) {
  const { dialogs, toast, setView, refresh } = useApp();
  const art = cover
    ? <img className="poster-art" data-cover-title={card.title} src={cover} alt={card.title} loading="lazy" />
    : <div className="poster-art poster-placeholder"><span>{(card.title || '?').slice(0, 2)}</span></div>;

  const stateTag = () => {
    const total = num(card.file_count), watched = num(card.watched_count);
    switch (card.watch_state) {
      case 'done': return <span className="poster-state is-done" title="本地全部看完">✓ 已看完</span>;
      case 'partial': return <span className="poster-state is-part" title={`已看 ${watched}/${total}`}>已看 {watched}/{total}</span>;
      case 'watching': return <span className="poster-state is-watching" title="有在看">在看</span>;
      case 'listed': return <span className="poster-state is-listed" title="看过的列表里记录为看过">看过</span>;
      default: return <span className="poster-state is-none" title="还没有看过">未看</span>;
    }
  };

  const openSetCover = async () => {
    const chosen = await dialogs.cover({ title: card.title });
    if (!chosen) return;
    if (chosen.clear) { onChanged?.(card.title, true); return; }
    const r = await call('set_cover', card.title, chosen.data, chosen.srcType)
    if (r && r.ok) { toast('封面已更新'); onChanged?.(card.title, true); } else toast((r && r.error) || '设定失败', false);
  };
  const openRate = async () => {
    const metaKey = card.work_key || card.group_id || card.title;
    const r = await call('get_work_meta', [metaKey])
    const cur = ((r && r.items) || {})[metaKey] || {};
    const rating = await dialogs.prompt({ title: '评分', message: `给「${card.work_title || card.title}」打分（0-5，留空清除）`, value: cur.rating ? String(cur.rating) : '' });
    if (rating === null) return;
    const tags = await dialogs.prompt({ title: '标签', message: '标签（逗号分隔，最多 3 个）', value: cur.tags || '' });
    if (tags === null) return;
    await call('save_work_meta', metaKey, Number(rating) || 0, tags)
    toast('已保存'); onChanged?.();
  };
  const deleteSeries = async () => {
    const ok = await dialogs.confirm({
      title: `删除「${card.title}」的本地文件`,
      message: '这部作品的全部本地文件将被移入回收站；观看进度、历史记录、看过的列表全部保留。',
      confirmText: '确认删除本地文件',
    });
    if (!ok) return;
    await call('delete_local_files', [], card.group_id)
    toast('已移入回收站'); refresh();
  };

  if (card.readonly) {
    const ids = (card.watched_ids && card.watched_ids.length ? card.watched_ids : [card.id])
      .map((v: any) => num(v)).filter((v: number) => v > 0);
    return (
      <div className="poster-card is-readonly" data-title={card.title}>{art}{stateTag()}
        <div className="poster-body">
          <div className="poster-title" title={card.title}>{card.title}</div>
          <div className="poster-meta">看过 · 本地暂无文件</div>
          <div className="poster-tags"><MetaTags meta={card.meta || {}} /></div>
          <div className="poster-actions">
            {editMode && ids.length ? <Btn action="rename-watched-group" onClick={() => void (async () => {
              const name = await dialogs.prompt({ title: '改名', message: '修改这部作品显示的名称', value: card.title });
              if (name === null) return;
              for (const id of ids) await call('update_watched', id, name, name)
              toast('名称已更新'); onChanged?.();
            })()}>改名</Btn> : null}
            {editMode ? <Btn action="rate-work" onClick={() => void openRate()}>评分</Btn> : null}
            {editMode ? <Btn action="set-cover" onClick={() => void openSetCover()}>设定封面</Btn> : null}
          </div>
        </div>
      </div>
    );
  }
  const seasons = card.season_count > 1 ? <span className="poster-tag">{card.season_count} 季</span> : null;
  const progress = card.playing_count ? <span className="poster-tag amber">在看 {num(card.playing_count)}</span> : null;
  const removedTag = card.all_done && num(card.removable_count) === 0 ? <span className="poster-tag amber">本地文件已移除</span> : null;
  return (
    <div className="poster-card" data-title={card.title}>{art}{stateTag()}
      <div className="poster-body">
        <div className="poster-title" title={card.title}>{card.title}</div>
        <div className="poster-meta">{num(card.file_count)} 集</div>
        <div className="poster-tags">{seasons}{progress}{removedTag}<MetaTags meta={card.meta || {}} /></div>
        <div className="poster-actions">
          {editMode ? <Btn action="rename-work" onClick={() => void (async () => {
            const name = await dialogs.prompt({ title: '改名', message: '修改这部作品显示的名称', value: card.title });
            if (name === null) return;
            await call('rename_work', card.group_id, name);
            toast('名称已更新'); onChanged?.();
          })()}>改名</Btn> : null}
          {editMode && card.all_done && num(card.removable_count) > 0
            ? <Btn className="btn-danger" action="delete-series-files" onClick={() => void deleteSeries()}>清理本地文件</Btn> : null}
          {editMode ? <Btn action="rate-work" onClick={() => void openRate()}>评分</Btn> : null}
          {editMode ? <Btn action="set-cover" onClick={() => void openSetCover()}>设定封面</Btn> : null}
          <Btn action="goto" onClick={() => setView('library', { keyword: card.search_keyword || card.title })}>查看分集</Btn>
        </div>
      </div>
    </div>
  );
}

export function PosterGrid({ cards, covers, editMode, onChanged, emptyText = '还没有作品卡片', emptySub = '先扫描目录；封面可在「后台进程」页抓取' }: {
  cards: any[]; covers: Record<string, string>; editMode?: boolean;
  onChanged?: (title?: string, coverOnly?: boolean) => void;
  emptyText?: string; emptySub?: string;
}) {
  if (!cards.length) return <Empty text={emptyText} sub={emptySub} />;
  return <div className="poster-grid">{cards.map((c, i) => (
    <PosterCard key={i} card={c} cover={covers[c.title]} editMode={editMode} onChanged={onChanged} />
  ))}</div>;
}

// 通用封面图（带缓存，避免整墙重传）
export function CachedCover({ title, covers }: { title: string; covers: Record<string, string> }) {
  const url = covers[title] || coverUriMap([title])[title];
  return url
    ? <img className="poster-art" data-cover-title={title} src={url} alt={title} loading="lazy" />
    : <div className="poster-art poster-placeholder"><span>{(title || '?').slice(0, 2)}</span></div>;
}
