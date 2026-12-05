import React, { useEffect, useState } from 'react';
import { call } from '../bridge/api';
import { useApp } from '../state/store';
import { Btn, Empty, Field, Switch } from '../ui/common';
import { num } from '../utils/covers';

const TABS: [string, string][] = [
  ['player', '播放与记录'], ['keys', '播放控制键位'], ['match', '中文名与刮削'], ['search', '全盘快搜'],
  ['blacklist', '视频黑名单'], ['obsidian', 'Obsidian 笔记'], ['library', '媒体库体检'],
  ['backup', '备份与导出'], ['about', '数据与外观'],
];

export function SettingsView({ panelMode }: { panelMode: string }) {
  const { toast, setView, posterColumns, setPosterColumns, refresh } = useApp();
  const [tab, setTab] = useState(TABS[0][0]);
  const [s, setS] = useState<any>({});
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let alive = true;
    call('get_settings').then((d) => { if (alive) { setS(d || {}); setLoading(false); } }).catch(() => { if (alive) setLoading(false); });
    return () => { alive = false; };
  }, []);

  // settings 值统一存在本地 draft，保存时一次收全量字段
  const [draft, setDraft] = useState<Record<string, any>>({});
  const get = (key: string, fallback?: any) => draft[key] !== undefined ? draft[key] : (s[key] !== undefined ? s[key] : fallback);
  const set = (key: string, v: any) => setDraft((d) => ({ ...d, [key]: v }));
  const on = (key: string, fb = false) => { const v = get(key, fb); return v === true || v === 1 || v === '1' || v === 'true' || v === 'on'; };

  const save = async () => {
    const data = { ...s, ...draft };
    const r = await call<any>('save_settings', data);
    if (r && r.ok !== false) {
      if (data.poster_columns != null) setPosterColumns(Number(data.poster_columns));
      toast('设置已保存');
      if (panelMode) { void call('open_panel', panelMode); }
      else { refresh(); }
    } else toast((r && r.error) || '保存失败', false);
  };

  const input = (key: string, opts: any = {}) => (
    <input className="input" type={opts.type || 'text'} min={opts.min} max={opts.max} step={opts.step}
      value={get(key, opts.fallback ?? '') ?? ''} placeholder={opts.placeholder}
      onChange={(e) => set(key, e.target.value)} />
  );
  const sw = (key: string, label: string, desc: string, fb = false) => (
    <Switch on={on(key, fb)} label={label} desc={desc} onToggle={(v) => set(key, v ? 1 : 0)} />
  );

  const d = s.dictionary || {}, o = s.obsidian || {};

  return (
    <>
      {panelMode ? <div className="panel-toolbar"><span className="panel-toolbar-title">设置</span>
        <Btn onClick={() => void call('close_panel', panelMode)}>关闭 ✕</Btn></div> : null}
      <div className="settings-modal-inline">
        <div className="settings-head"><h2>设置</h2></div>
        <div className="settings-body">
          <nav className="settings-nav">
            {TABS.map(([id, label]) => (
              <button key={id} className={`settings-nav-item ${tab === id ? 'active' : ''}`} onClick={() => setTab(id)}>{label}</button>
            ))}
          </nav>
          <div className="settings-pane">
            {loading ? <div className="settings-loading">正在读取设置…</div> : <>
              {tab === 'player' && <div className="pane active"><div className="card"><h3>播放器与记录</h3>
                <Field label="PotPlayer 可执行文件路径" tip={s.potplayer_exists ? '已找到该文件' : '⚠ 文件不存在，请修正路径'}>{input('potplayer_path')}</Field>
                <Field label="蓝牙音箱名称（可选）" tip={<span>填系统里显示的音箱名（写一部分即可，不区分大小写），留空表示不启用。<b>点播放时</b>：音箱已连上但被切到别的输出 → 自动切回它；音箱真的断开了 → 弹提示。蓝牙链路断联时 Windows 无法由软件可靠自动重连，需手动连一次。</span>}>
                  {input('bluetooth_speaker_name', { placeholder: '例如 Aura Studio 5' })}</Field>
                {sw('embed_player', '在软件内播放 PotPlayer', '播放器窗口直接嵌入本软件；嵌入失败会自动切回独立窗口，播放和历史记录都不中断', true)}
                <Field label="播放状态轮询间隔（秒）">{input('poll_interval_sec', { type: 'number', min: 1, max: 30 })}</Field>
                <Field label="自动标记「已看完」的进度阈值（%）">{input('complete_percent', { type: 'number', min: 50, max: 100 })}</Field>
                <Field label="片头忽略（秒）" tip="看不够这么久不留续播点，避免「点开几秒就被记成在看」">{input('ignore_seconds_at_start', { type: 'number', min: 0, max: 600, fallback: 30 })}</Field>
                <Field label="最低续播进度（%）">{input('min_resume_percent', { type: 'number', min: 0, max: 50, fallback: 5 })}</Field>
                <Field label="片尾忽略（%）" tip="剩余不足这个比例就直接算看完">{input('ignore_percent_at_end', { type: 'number', min: 0, max: 30, fallback: 8 })}</Field>
                {sw('daemon_auto_start', '启动软件时自动开启后台记录', '默认开启：打开本软件就自动拉起托盘守护并续记播放进度', true)}
                {sw('recording_enabled', '启用播放记录', '关闭后守护进程不再写入历史', true)}
                {sw('auto_sync_watched', '看完自动同步到看过的列表', '每判定看完一集就把这部作品补进「看过的列表」', true)}
                {sw('autostart_enabled', '开机自动启动后台记录', '写当前用户注册表 Run 项，无需管理员权限')}
              </div></div>}

              {tab === 'keys' && <div className="pane active"><div className="card"><h3>播放控制键位</h3>
                <div className="notice">PotPlayer 不提供公开的运行时控制接口，播放/暂停、停止、倍速、全屏是把<b>快捷键投递到播放器窗口</b>实现的。
                  不同版本默认键位可能不同，可在 PotPlayer 里按 F5 → 快捷键核对后在此修改。</div>
                <div className="grid-2">
                  <Field label="播放 / 暂停">{input('pot_key_play_pause', { fallback: 'SPACE' })}</Field>
                  <Field label="停止">{input('pot_key_stop', { fallback: 'S' })}</Field>
                  <Field label="加速">{input('pot_key_faster', { fallback: 'C' })}</Field>
                  <Field label="减速">{input('pot_key_slower', { fallback: 'X' })}</Field>
                  <Field label="恢复正常倍速">{input('pot_key_reset_speed', { fallback: 'Z' })}</Field>
                  <Field label="全屏（独立窗口时）">{input('pot_key_fullscreen', { fallback: 'ENTER' })}</Field>
                </div>
                <Field label="倍速快捷键每次步进" tip="倍速下拉每次先按「恢复正常倍速」归 1.0，再按 N 次「加速」。步进 0.1 时 1.25× 无法精确到达。">
                  <select className="input" value={get('pot_speed_step', '0.25')} onChange={(e) => set('pot_speed_step', e.target.value)}>
                    <option value="0.25">0.25×（默认，全部精确）</option><option value="0.1">0.1×</option><option value="0.5">0.5×</option>
                  </select>
                </Field>
              </div></div>}

              {tab === 'match' && <div className="pane active"><div className="btn-row" style={{ marginBottom: 12 }}>
                <Btn onClick={() => void call('rematch_all', false).then(() => { toast('已重新匹配'); refresh(); })}>重新匹配未识别标题</Btn>
                <Btn title="清空刮削缓存后重新联网匹配，手改过的中文名不会被覆盖"
                  onClick={() => void call('rematch_all', true).then(() => { toast('已强制重新刮削'); refresh(); })}>强制重新刮削</Btn>
              </div><div className="card"><h3>中文名自动匹配</h3>
                <div className="notice">只在<b>导入列表 / 扫描目录 / 手动点「重新匹配」</b>时执行，没有定时任务。
                  顺序：内置离线词典 → 本地已学对照 → 在线 Bangumi（未命中且允许联网时才查）。导入预览里改过的中文名会被永久记住。</div>
                <p className="hint">当前词典 {num(d.alias_total)} 条 · 未匹配 {num(d.unmatched)} 条 · 在线检索{d.online_available ? '已启用' : '已禁用或已降级'}</p>
                <Field label="列表展示标题" tip="只影响列表和图卡的显示文字，不改已匹配的中文名，也不影响播放记录与历史。">
                  <select className="input" value={get('title_lang_pref', 'cn')} onChange={(e) => set('title_lang_pref', e.target.value)}>
                    <option value="cn">中文名优先（推荐）</option><option value="orig">原文名优先（日文 / 英文）</option>
                  </select>
                </Field>
                <Field label="元数据来源策略">
                  <select className="input" value={get('metadata_source', 'cache_first')} onChange={(e) => set('metadata_source', e.target.value)}>
                    <option value="cache_first">离线词典优先，未命中再联网（推荐）</option>
                    <option value="online_first">导入时总是尝试联网校准</option><option value="local_only">仅使用离线词典，完全不联网</option>
                  </select>
                </Field>
                <Field label="HTTP 代理（可选）" tip="本机直连境外元数据接口超时；填代理后保存设置，下次导入即可实时补全长尾作品。">
                  {input('http_proxy', { placeholder: '例如 http://127.0.0.1:7890' })}</Field>
                <Field label="Bangumi API 地址">{input('bangumi_base')}</Field>
                <Field label="刮削请求间隔（毫秒）" tip="任意两次在线请求的最小间隔，默认 250ms。">{input('bangumi_rate_ms', { type: 'number', min: 0, max: 5000, step: 50 })}</Field>
                <Field label="429 限流后退避（秒）">{input('bangumi_backoff_sec', { type: 'number', min: 30, max: 3600, step: 10 })}</Field>
                <Field label="未命中/失败结果缓存（小时）">{input('online_negative_ttl_sec', { type: 'number', min: 1, max: 720 })}</Field>
                <Field label="已命中结果缓存（天，0 = 永久）">{input('online_cache_ttl_days', { type: 'number', min: 0, max: 3650 })}</Field>
              </div></div>}

              {tab === 'search' && <div className="pane active"><div className="card"><h3>全盘快搜（Everything）</h3>
                <p className="hint">默认优先用 es.exe，其次 Everything 的 HTTP 服务；两者都没启用时自动降级为媒体库检索，功能始终可用。</p>
                <Field label="es.exe 路径（可选，留空即用默认）" tip="留空会自动使用 D:\tool\Everything\es.exe。需完整版 Everything。">
                  {input('everything_es_path', { placeholder: '留空 = D:\\tool\\Everything\\es.exe' })}</Field>
                <Field label="Everything HTTP 服务地址（可选）">{input('everything_http_url', { placeholder: '例如 http://127.0.0.1:8080' })}</Field>
                <Field label="HTTP 服务用户名 / 密码（可选）">
                  <div className="field-inline">{input('everything_http_user', { placeholder: '用户名（留空=无认证）' })}{input('everything_http_pass', { placeholder: '密码', type: 'password' })}</div>
                </Field>
                <Field label="Everything 主程序路径（可选，留空即用默认）">{input('everything_app_path')}</Field>
                <div className="btn-row"><Btn className="btn-primary" onClick={() => void call('everything_open')}>打开 Everything</Btn>
                  <Btn onClick={() => setView('quicksearch')}>去全盘快搜</Btn></div>
              </div></div>}

              {tab === 'blacklist' && <div className="pane active"><div className="card"><h3>视频黑名单</h3>
                <div className="notice">名称包含任一关键词的视频，会在媒体库、剧集墙、扫描结果、看过的列表、播放历史、继续观看、追剧列表与全盘快搜里默认不展示（不区分大小写）。
                  它只是展示层过滤：<b>不删本地文件、不删播放记录、也不删追剧清单条目</b>。</div>
                {sw('blacklist_enabled', '启用黑名单过滤', '默认开启；关闭后所有位置正常展示全部视频', true)}
                <Field label="黑名单关键词（逗号 / 顿号 / 分号 / 换行分隔）" tip="按「名称包含」匹配：短英文词可能误伤正常片名，发现误伤把它从词表里删掉即可。">
                  <textarea className="input" value={get('video_blacklist', '')} onChange={(e) => set('video_blacklist', e.target.value)} placeholder="例如：daas,sone,三上悠亚" /></Field>
                <Field label="路径黑名单（每个路径一行）" tip="按「路径包含」匹配：填写一个目录或路径片段，该路径下的所有视频都不展示。同样只是展示层过滤，不删本地文件。">
                  <textarea className="input" value={get('video_blacklist_paths', '')} onChange={(e) => set('video_blacklist_paths', e.target.value)} placeholder={'例如：D:\\片库\\里番'} /></Field>
              </div></div>}

              {tab === 'obsidian' && <div className="pane active"><div className="btn-row" style={{ marginBottom: 12 }}>
                <Btn onClick={() => void call('obsidian_sync').then(() => { toast('已同步到 Obsidian'); refresh(); })}>同步到 Obsidian</Btn>
                <Btn onClick={() => void call('obsidian_open_folder')}>打开笔记目录</Btn>
              </div><div className="card"><h3>Obsidian 知识沉淀</h3>
                <div className="notice">把<b>开发流程、自测结果、优化路线图、功能缺口</b>自动写进 vault 下独立的
                  <span className="mono"> {o.folder || 'Magic Video'} </span>文件夹。只读你已有的笔记、只写这个文件夹；每篇笔记的「我的批注」区在同步时<b>原样保留</b>。</div>
                <p className="hint">状态：{o.resolvable ? <span className="badge green">可同步</span> : <span className="badge amber">需指定 vault</span>}
                  · 已生成 {num(o.note_count)} 篇笔记 · 上次同步 {o.last_sync || '尚未同步'}</p>
                <div className="grid-2">
                  <Field label="Obsidian vault 路径" tip={`检测到 ${num((o.vaults || []).length)} 个 vault；多个时不会自动猜，请在此明确指定。`}>
                    {input('obsidian_vault', { placeholder: '例如 C:\\Users\\...\\Obsidian Vault', fallback: o.configured_vault || o.auto_detected_vault || '' })}</Field>
                  <Field label="笔记文件夹（vault 内相对路径）">{input('obsidian_folder', { fallback: o.folder || 'Magic Video' })}</Field>
                </div>
                {sw('obsidian_auto_sync', '跑完单元测试自动同步', '命令行执行 cli.py test 通过后自动写入一次结果')}
              </div></div>}

              {tab === 'library' && <LibraryTab />}
              {tab === 'backup' && <BackupTab />}

              {tab === 'about' && <div className="pane active">
                <div className="card"><h3>外观与窗口</h3>
                  <Field label="主窗口尺寸" tip="下次启动生效">
                    <div className="field-inline">{input('window_width', { type: 'number' })}{input('window_height', { type: 'number' })}</div></Field>
                  <Field label="展示风格"><div className="tip">点右上角「深色 / 浅色」即可切换黑白两套主题，设置会保存到本机数据库。</div></Field>
                  <Field label="海报每行数量" tip="剧集墙、媒体库封面墙、看过的列表卡片都按此每行数量展示；数字越小封面越大。">
                    <select className="input" value={get('poster_columns', posterColumns)} onChange={(e) => { set('poster_columns', e.target.value); }}>
                      <option value={0}>自动铺满（按窗口宽度）</option>{[3, 4, 5, 6, 7, 8, 9, 10].map((n) => <option key={n} value={n}>每行 {n} 张</option>)}
                    </select>
                  </Field>
                </div>
                <div className="card"><h3>数据目录</h3>
                  <div className="btn-row"><Btn onClick={() => void call('open_data_folder')}>打开数据目录</Btn></div>
                  <p className="hint" style={{ margin: '10px 0 0' }}>数据库：<span className="mono">{s.db_path || ''}</span> · 所有数据仅保存在本机，不会上传。</p>
                </div>
              </div>}
            </>}
          </div>
        </div>
        <div className="settings-foot">
          <span className="hint">改动后点「保存设置」生效。</span>
          <div className="btn-row"><Btn onClick={() => { if (panelMode) void call('close_panel', panelMode); }}>取消</Btn>
            <Btn className="btn-primary" onClick={() => void save()}>保存设置</Btn></div>
        </div>
      </div>
    </>
  );
}

function LibraryTab() {
  const { toast, dialogs, refresh } = useApp();
  const [diag, setDiag] = useState<any>(null);
  const [oldP, setOldP] = useState(''); const [newP, setNewP] = useState('');
  const [preview, setPreview] = useState('');
  const diagnose = async () => { setDiag(await call('diagnose_library')); };
  const previewReloc = async () => {
    const r = await call<any>('preview_relocate', oldP, newP);
    setPreview(r && r.message ? r.message : JSON.stringify(r)); refresh();
  };
  const applyReloc = async () => {
    const r = await call<any>('apply_relocate', oldP, newP);
    toast(r && r.ok !== false ? '路径已修正' : '修正失败', !!(r && r.ok !== false));
    setDiag(await call('diagnose_library')); refresh();
  };
  const dismissMissing = async () => { await call('dismiss_missing', []); setDiag(await call('diagnose_library')); refresh(); };
  return <div className="pane active"><div className="card"><h3>媒体库体检与路径重定位</h3>
    <p className="hint">移动硬盘换盘符、目录改名、网络盘掉线后，观看进度会完整保留——程序只把文件标为「缺失」，<b>绝不删记录、不动播放进度</b>。</p>
    <div className="btn-row"><Btn onClick={() => void diagnose()}>检查媒体库</Btn></div>
    <div className="hint" style={{ marginTop: 10 }}>
      {diag ? <><div className="table-wrap"><table><thead><tr><th>目录</th><th>状态</th><th>文件数</th><th>缺失</th><th>上次扫描</th></tr></thead><tbody>
        {(diag.directories || []).map((d: any, i: number) => <tr key={i}>
          <td className="mono" style={{ fontSize: 12 }}>{d.path}</td>
          <td>{d.reachable ? <span className="badge green">可达</span> : <span className="badge amber">不可达</span>}</td>
          <td>{num(d.files)}</td><td>{d.missing ? <span className="badge amber">{num(d.missing)}</span> : '—'}</td>
          <td>{d.last_scan_at ? String(d.last_scan_at).slice(5, 16) : '—'}</td>
        </tr>)}</tbody></table></div>
        {num(diag.total_missing) ? <div className="notice" style={{ marginTop: 12 }}>
          共 <b>{num(diag.total_missing)}</b> 个文件标记为缺失（观看进度与历史仍完整保留）。填新旧前缀整体修正：</div> : <p className="hint">没有缺失文件，无需重定位。</p>}
      </> : '点「检查媒体库」查看当前状态。'}
    </div>
    {diag && num(diag.total_missing) ? <>
      <Field label="原路径前缀"><input className="input" value={oldP} onChange={(e) => setOldP(e.target.value)} placeholder="例如 D:\Anime" /></Field>
      <Field label="新路径前缀"><input className="input" value={newP} onChange={(e) => setNewP(e.target.value)} placeholder="例如 E:\Anime" /></Field>
      <div className="btn-row"><Btn className="btn-primary" onClick={() => void previewReloc()}>预览影响</Btn>
        <Btn onClick={() => void applyReloc()}>应用修正</Btn>
        <Btn onClick={() => void dismissMissing()}>隐藏这些缺失文件</Btn></div>
      <div className="hint">{preview}</div>
    </> : null}
  </div></div>;
}

function BackupTab() {
  const { toast, setView, refresh } = useApp();
  const [info, setInfo] = useState('备份文件默认放在数据目录的 backups 文件夹。');
  const [exportInfo, setExportInfo] = useState('导出文件默认放在数据目录的 exports 文件夹。');
  const [path, setPath] = useState('');
  const backup = async () => {
    const r = await call<any>('export_backup');
    setInfo(r && r.path ? `已导出：${r.path}` : (r && r.message) || '导出完成');
  };
  const listBackups = async () => {
    const r = await call<any>('list_backups');
    setInfo(Array.isArray(r) && r.length ? r.map((b: any) => typeof b === 'string' ? b : b.path).join('\n') : '暂无备份');
  };
  const restore = async (mode: string) => {
    const r = await call<any>('import_backup', path, mode);
    toast(r && r.ok !== false ? '已恢复' : '恢复失败', !!(r && r.ok !== false)); refresh();
  };
  const exportCsv = async (kind: string) => {
    const r = await call<any>('export_table', kind);
    setExportInfo(r && r.path ? `已导出：${r.path}` : '导出完成');
  };
  return <><div className="pane active"><div className="card"><h3>数据备份与恢复</h3>
    <div className="notice">把播放记录、看过的列表、追剧清单、中文名对照等 9 张表导出成一个 JSON 文件。
      <b>每次恢复前都会自动把当前库再备份一份</b>，恢复本身也可回退。</div>
    <div className="btn-row"><Btn className="btn-primary" onClick={() => void backup()}>导出备份</Btn>
      <Btn onClick={() => void listBackups()}>查看已有备份</Btn></div>
    <p className="hint" style={{ margin: '8px 0 0', whiteSpace: 'pre-wrap' }}>{info}</p>
    <Field label="从备份文件恢复"><div className="btn-row">
      <input className="input" value={path} onChange={(e) => setPath(e.target.value)} placeholder="粘贴备份 JSON 的完整路径" />
      <Btn onClick={() => void restore('merge')}>仅新增</Btn><Btn onClick={() => void restore('overwrite')}>覆盖</Btn>
    </div><div className="tip">「仅新增」只补缺失数据、不改现有记录；「覆盖」用备份整库替换当前数据。</div></Field>
  </div><div className="card"><h3>导出表格 / NFO</h3>
    <div className="notice">给 Excel 或 Kodi 用的导出，<b>只写数据目录的 exports 文件夹，绝不写进视频目录</b>。CSV 带 UTF-8 BOM。</div>
    <div className="btn-row">
      <Btn onClick={() => void exportCsv('history')}>历史记录 CSV</Btn>
      <Btn onClick={() => void exportCsv('watched')}>看过的列表 CSV</Btn>
      <Btn onClick={() => void exportCsv('media')}>媒体库 CSV</Btn>
      <Btn onClick={() => void call('export_nfo').then(() => setExportInfo('NFO 已导出'))}>导出 NFO</Btn>
      <Btn onClick={() => void call('open_export_folder')}>打开导出目录</Btn>
    </div>
    <p className="hint" style={{ margin: '8px 0 0' }}>{exportInfo}</p>
  </div></div></>;
}
