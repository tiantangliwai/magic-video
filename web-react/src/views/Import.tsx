import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Empty, Btn } from '../ui/common';
import { num } from '../utils/covers';

export function ImportView() {
  const { setView, toast } = useApp();
  const [dict, setDict] = useState<any>({});
  const [text, setText] = useState('');
  const [previewRows, setPreviewRows] = useState<any[]>([]);
  const [match, setMatch] = useState<any>({});
  const [groups, setGroups] = useState<any[]>([]);
  const [listPath, setListPath] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    call('dictionary_status').then((d) => setDict(d || {})).catch(() => {});
  }, []);

  const applyPreview = (data: any) => {
    setPreviewRows(data.rows || []); setMatch(data.match || {}); setGroups(data.groups || []);
  };

  const doPreview = async () => {
    setBusy(true);
    try { applyPreview(await call('preview_import', text)); }
    catch (e: any) { toast(`解析失败：${e.message || e}`, false); }
    setBusy(false);
  };
  const doCommit = async () => {
    const payload = {
      rows: previewRows.map((r, i) => ({
        ...r,
        title_cn: (document.querySelector(`[data-cn-row="${i}"]`) as HTMLInputElement)?.value ?? r.title_cn,
        skip: !!(document.querySelector(`[data-skip-row="${i}"]`) as HTMLInputElement)?.checked,
      })),
    };
    const r = await call<any>('commit_import', payload);
    if (r && r.ok) { toast(`已导入 ${r.added || 0} 条`); setPreviewRows([]); }
    else toast((r && r.error) || '导入失败', false);
  };
  const chooseFile = async () => {
    const r = await call<any>('choose_import_file');
    if (r && r.path) setListPath(r.path);
  };
  const doPreviewList = async () => {
    setBusy(true);
    try {
      const content = await call<string>('read_import_file', listPath);
      const filename = listPath.split(/[\\/]/).pop() || '';
      applyPreview(await call('preview_import_file', filename, content));
    } catch (e: any) { toast(`解析失败：${e.message || e}`, false); }
    setBusy(false);
  };
  const doCommitList = async () => {
    const payload = {
      rows: previewRows.map((r, i) => ({
        ...r,
        title_cn: (document.querySelector(`[data-cn-row="${i}"]`) as HTMLInputElement)?.value ?? r.title_cn,
        skip: !!(document.querySelector(`[data-skip-row="${i}"]`) as HTMLInputElement)?.checked,
      })),
    };
    const r = await call<any>('commit_import_list', payload);
    if (r && r.ok) { toast(`已合并 ${r.added || 0} 条`); setPreviewRows([]); }
    else toast((r && r.error) || '合并失败', false);
  };

  return (
    <>
      <div className="card">
        <h3>导入看过的动漫列表</h3>
        <p className="hint">每行一个作品，支持 <b>作品名</b>、<b>作品名 S2 01-12</b>、<b>作品名 第1季 1-25集</b>，
          也支持 CSV「作品名,季,起始集,结束集」。以 # 开头的行会被忽略。</p>
        <div className="notice">点「解析预览」时就会自动匹配中文名：先查随程序自带的离线词典（{num(dict.builtin_terms)} 部作品）与本地已学对照（{num(dict.learned)} 条），
          未命中的外文名再尝试在线检索。结果当场写入数据库，没有定时任务；预览里的中文名可以直接改，改动会被记住。</div>
        <div className="field"><textarea className="input" value={text} onChange={(e) => setText(e.target.value)}
          placeholder={'进击的巨人\n更衣人偶坠入爱河 S2 01-12\n葬送的芙莉莲,1,1,28\nSono Bisque Doll wa Koi wo Suru\nAttack on Titan 第1季 1-25'} /></div>
        <div className="btn-row" style={{ marginBottom: 16 }}>
          <Btn className="btn-primary" disabled={busy} onClick={() => void doPreview()}>解析预览并匹配中文名</Btn>
          <Btn disabled={!previewRows.length} onClick={() => void doCommit()}>确认导入</Btn>
          <Btn onClick={() => setView('watched')}>查看已导入</Btn>
        </div>
        <PreviewBlock rows={previewRows} match={match} groups={groups} />
      </div>
      <div className="card" style={{ marginTop: 14 }}>
        <h3>导入清单文件（MAL / Bangumi）</h3>
        <p className="hint">支持 MyAnimeList 导出的 <span className="mono">animelist.xml</span> 与 Bangumi Takeout 的
          <span className="mono">.json</span>（数组或「每行一个对象」都行）。解析后先给<b>差异报告</b>：
          只本地有 / 只清单有 / 进度不同 / 中文名冲突 / 本地已有文件但没记录，确认后才写库。</p>
        <div className="field"><label>清单文件路径</label>
          <div style={{ display: 'flex', gap: 9 }}>
            <input className="input" value={listPath} onChange={(e) => setListPath(e.target.value)} placeholder="例如 D:\Downloads\animelist.xml" />
            <Btn onClick={() => void chooseFile()}>浏览</Btn>
          </div></div>
        <div className="btn-row">
          <Btn className="btn-primary" disabled={busy} onClick={() => void doPreviewList()}>解析清单并对比</Btn>
          <Btn disabled={!previewRows.length} onClick={() => void doCommitList()}>按差异报告合并</Btn>
        </div>
        <div className="hint">合并规则：进度<b>只增不减</b>（清单里的旧进度一律忽略，绝不降级）·
          中文名只补空，手改的名字永不被覆盖 · 不会删除任何已有记录。</div>
      </div>
    </>
  );
}

function PreviewBlock({ rows, match, groups }: { rows: any[]; match: any; groups: any[] }) {
  if (!rows.length) return <Empty text="等待输入" sub="粘贴清单后点击「解析预览并匹配中文名」" />;
  const onlineNote = match.online_available ? '在线检索已启用（连通性在本次导入时实测）'
    : '在线检索已降级为离线词典；可在设置里配置代理后点「重新匹配」';
  return (
    <>
      <div className="notice">{onlineNote} · 共 {rows.length} 条，{groups.length} 部作品</div>
      <div className="table-wrap"><table><thead><tr>
        <th><input type="checkbox" data-skip-all /></th><th>原名</th><th>中文名（可改）</th><th>季</th><th>集数</th><th>方式</th>
      </tr></thead><tbody>
        {rows.map((r, i) => (
          <tr key={i}>
            <td><input type="checkbox" data-skip-row={i} /></td>
            <td>{r.title || r.raw_text || ''}</td>
            <td><input className="input" data-cn-row={i} defaultValue={r.title_cn || ''} /></td>
            <td>{r.season_no || '—'}</td>
            <td>{r.episode_from ? `${r.episode_from}–${r.episode_to || r.episode_from}` : '—'}</td>
            <td>{r.match_by || '—'}</td>
          </tr>
        ))}
      </tbody></table></div>
    </>
  );
}
