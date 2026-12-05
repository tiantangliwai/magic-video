// React 前端唯一的后端调用入口：桌面端是 Rust wry IPC shim，PWA 端是 pwa.js
// 伪造的同名 Promise 接口。业务代码禁止直接碰 window.pywebview。
export type ApiMap = Record<string, (...args: any[]) => Promise<any>>;

declare global {
  interface Window {
    pywebview?: { api: ApiMap };
    __MAGIC_BRIDGE_READY__?: boolean;
    __MAGIC_PWA_SERVED__?: boolean;
    __MV_TOKEN?: string;
  }
}

export function apiReady(): boolean {
  return !!(window.pywebview && window.pywebview.api);
}

export function waitApi(): Promise<void> {
  if (apiReady()) return Promise.resolve();
  return new Promise((resolve) => {
    window.addEventListener('pywebviewready', () => resolve(), { once: true });
    // pywebview 在个别版本里只建对象不发事件，兜底轮询一小段时间。
    let tries = 0;
    const timer = window.setInterval(() => {
      if (apiReady() || ++tries > 50) {
        window.clearInterval(timer);
        resolve();
      }
    }, 20);
  });
}

export async function call<T = any>(name: string, ...args: any[]): Promise<T> {
  await waitApi();
  const fn = window.pywebview!.api[name];
  if (typeof fn !== 'function') throw new Error(`后端方法不存在：${name}`);
  return fn.apply(window.pywebview!.api, args) as Promise<T>;
}

export function num(v: any): number {
  const n = Number(v);
  return Number.isFinite(n) ? n : 0;
}

export function pct(a: any, b: any): number {
  const total = num(b);
  return total > 0 ? Math.min(100, Math.round((num(a) / total) * 100)) : 0;
}

export function fmtTime(ms: any): string {
  const total = Math.max(0, Math.floor(num(ms) / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
    : `${m}:${String(s).padStart(2, '0')}`;
}

export function fmtDate(v: any): string {
  if (!v) return '';
  const d = new Date(v);
  if (Number.isNaN(d.getTime())) return String(v);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

export function shortDate(v: any): string {
  const s = fmtDate(v);
  return s.slice(5);
}

export function hasText(v: any): boolean {
  return String(v ?? '').trim().length > 0;
}
