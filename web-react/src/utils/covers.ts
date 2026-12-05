// 封面 data URI 进程内缓存：同一作品只向后端要一次。
// 与各视图组件解耦，纯数据层，不碰 DOM。
import { call } from '../bridge/api';

const cache = new Map<string, string>();

export function coverUriMap(titles: any[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const raw of new Set((titles || []).map((t) => String(t == null ? '' : t)))) {
    const v = cache.get(raw);
    if (v) out[raw] = v;
  }
  return out;
}

// 标题必须原样作为 key（含首尾空格），trim 只用来判断纯空白。
export async function coverUris(
  titles: any[],
  onBatch?: (partial: Record<string, string>) => void,
): Promise<Record<string, string>> {
  const list = [...new Set((titles || []).map((t) => String(t == null ? '' : t)).filter((t) => t.trim()))];
  const need = list.filter((t) => !cache.has(t));
  const BATCH = 40;
  for (let i = 0; i < need.length; i += BATCH) {
    const slice = need.slice(i, i + BATCH);
    try {
      const got = await call<Record<string, string>>('cover_data_uris', slice);
      Object.entries(got || {}).forEach(([k, v]) => cache.set(k, v));
    } catch (_) { /* 降级为占位图 */ }
    if (typeof onBatch === 'function') {
      const partial: Record<string, string> = {};
      list.forEach((t) => { const v = cache.get(t); if (v) partial[t] = v; });
      onBatch(partial);
    }
    await new Promise((r) => setTimeout(r, 0)); // 让出渲染线程，卡片逐批补图
  }
  return coverUriMap(list);
}

export function invalidateCoverCache(title?: string) {
  if (title) {
    const key = String(title == null ? '' : title);
    cache.delete(key);            // 原样标题（含首尾空格）
    cache.delete(key.trim());     // 兼容历史遗留的 trim key
    return;
  }
  cache.clear();
}

// 设定 / 清除封面后只重取这一张，不 invalidate 全表、不整墙 reload。
// onCover 回传原样标题 → 新 URI，调用方只改这一张卡片的 state。
export async function refreshPosterCoverCard(
  title: string,
  onCover?: (title: string, uri: string) => void,
): Promise<string> {
  const key = String(title == null ? '' : title);
  invalidateCoverCache(key);
  const got = await coverUris([key]);
  const uri = got[key] || '';
  if (uri && typeof onCover === 'function') onCover(key, uri);
  return uri;
}

let warmStarted = false;
export async function warmCoverCache() {
  if (warmStarted) return;
  warmStarted = true;
  try {
    const data = await call<any>('get_poster_wall', { keyword: '', source: 'all', match_state: '' });
    const titles = Object.keys((data && data.covers) || {});
    if (titles.length) await coverUris(titles);
  } catch (_) { /* 预热失败不影响任何页面 */ }
}

export function fmtMs(ms: any): string {
  const s = Math.max(0, Math.floor(Number(ms || 0) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}`;
  return `${m}:${String(sec).padStart(2, '0')}`;
}

export function shortDate(v: any): string {
  return v ? String(v).slice(5, 16) : '—';
}

export function num(v: any): number {
  const n = Number(v || 0);
  return Number.isFinite(n) ? n : 0;
}

export function fmtSize(bytes: any): string {
  const n = Number(bytes || 0);
  if (n >= 1024 * 1024 * 1024) return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${Math.round(n / 1024)} KB`;
}
