import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty } from '../ui/common';
import { num, shortDate, fmtSize } from '../utils/covers';

export function ScanView() {
  const { refreshKey, refresh, toast } = useApp();
  const [dirs, setDirs] = useState<any[]>([]);
  const [path, setPath] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    call('get_directories').then((d) => { if (alive) setDirs(d || []); }).catch(() => {});
    return () => { alive = false; };
  }, [refreshKey]);

  const chooseDir = async () => {
    const r = await call<any>('choose_directory');
    if (r && r.path) setPath(r.path);
  };
  const addDir = async () => {
    if (!path.trim()) { toast('请先填写目录路径', false); return; }
    setBusy(true);
    const r = await call<any>('add_directory', path.trim());
    setBusy(false);
    if (r && r.ok) { toast('目录已添加，正在扫描…'); setPath(''); refresh(); }
    else toast((r && r.error) || '添加失败', false);
  };
  const scanNow = async () => {
    setBusy(true);
    const r = await call<any>('scan_now');
    setBusy(false);
    if (r && r.ok !== false) toast(`扫描完成，发现 ${num(r.found || r.added)} 个文件`);
    else toast((r && r.error) || '扫描失败', false);
    window.setTimeout(() => refresh(), 3000);
  };
  const toggleDir = async (d: any) => {
    await call('set_directory_enabled', num(d.id), !num(d.enabled));
    refresh();
  };
  const removeDir = async (d: any) => {
    await call('remove_directory', num(d.id));
    toast('目录已移除'); refresh();
  };

  return (
    <>
      <div className="card">
        <h3>添加扫描目录</h3>
        <p className="hint">把已下载视频的存放位置加进来，软件会扫描其中的视频文件。目录只是本地路径，不会上传任何数据。</p>
        <div className="field"><label>目录路径</label>
          <div style={{ display: 'flex', gap: 9 }}>
            <input className="input" value={path} onChange={(e) => setPath(e.target.value)} placeholder="例如 D:\Anime" />
            <Btn onClick={() => void chooseDir()}>浏览…</Btn>
            <Btn className="btn-primary" disabled={busy} onClick={() => void addDir()}>添加</Btn>
          </div></div>
        <div className="btn-row">
          <Btn disabled={busy} onClick={() => void scanNow()}>立即扫描全部目录</Btn>
        </div>
      </div>
      <div className="card">
        <div className="section-head"><h3>已添加的目录</h3><span className="badge blue">{dirs.length} 个</span></div>
        <div className="table-wrap"><table><thead><tr>
          <th>路径</th><th>状态</th><th>文件数</th><th>上次扫描</th><th></th>
        </tr></thead><tbody>
          {dirs.length ? dirs.map((d, i) => (
            <tr key={i}>
              <td className="mono" style={{ fontSize: 12 }}>{d.path}</td>
              <td>{num(d.enabled) ? <span className="badge green">已启用</span> : <span className="badge amber">已停用</span>}</td>
              <td>{num(d.files)}</td>
              <td>{shortDate(d.last_scan_at)}</td>
              <td><div className="btn-row" style={{ justifyContent: 'flex-end' }}>
                <Btn onClick={() => void toggleDir(d)}>{num(d.enabled) ? '停用' : '启用'}</Btn>
                <Btn className="btn-danger" onClick={() => void removeDir(d)}>移除</Btn>
              </div></td>
            </tr>
          )) : <tr><td colSpan={5}><Empty text="还没有添加目录" sub="在上方添加视频存放位置" /></td></tr>}
        </tbody></table></div>
      </div>
    </>
  );
}
