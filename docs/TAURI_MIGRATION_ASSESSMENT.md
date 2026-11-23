# Magic Video → Tauri + React 迁移评估报告与改造方案

> 文档性质：**决策评估**（非发版交付文档，不进安装包 `stage_docs()` 白名单）
> 评估基准：代码库 HEAD（`daa3e72`），版本 `v0.1.9`，评估日期 2026-11-23
> 依据：对 `app/`、`web/`、`tests/`、`installer/`、`build_dist.py` 的逐文件实测，非估算性描述。文中 `路径:行号` 均可复核。

---

## 1. 执行摘要（先看结论）

### 1.1 一句话结论

**技术上完全可行，但不建议「推倒重写式」整体替换。** 现有产品的真正重量在**业务后端与原生层**（1.43 万行 Python + 124 个 API + 1122 个测试 + 8 类 Windows 原生能力），而不在前端壳；Tauri 能替掉的是**壳和前端工程化**，替不掉也不该替掉的是**已经打磨到 v0.1.9 的业务逻辑与数据资产**。因此最优解是**「Tauri + React 做壳和界面，Python 业务后端以 sidecar 进程保留」的渐进混合迁移**，而不是把后端也改写成 Rust。

### 1.2 关键数字（实测）

| 项目 | 数量 | 说明 |
|---|---:|---|
| Python 后端 | `app/` 40+ 模块 / **14,268 行** | `api.py` 单文件 3383 行、约 124 个公开方法 |
| 前端 | **4,696 行** | `app.js` 3941 + `style.css` 585 + `index.html` 170；**零构建、零依赖** |
| 单元测试 | **1122 个**（上次全量 2026-11-20 全绿） | 57 个测试文件，标准库 `unittest` |
| 数据库表 | 11 张 | `library.db` + WAL，位于 `D:\magicvideo`（仓库外，与代码解耦） |
| Tauri 可接管的原生能力 | 6 类 | 单实例/托盘/自启/对话框/shell open/标题栏 |
| 必须重写或保留在 sidecar 的硬核 | 8 类 | PotPlayer 内嵌、WASAPI 蓝牙、回收站、守护进程等 |

### 1.3 三条路线对比

| 路线 | 做法 | 保留的资产 | 成本粗估（1 人，±50%） | 风险 | 推荐度 |
|---|---|---|---|---|---|
| **A 维持现状** | 继续 pywebview 迭代 | 全部 | 0 | 无新增；但 pywebview COM 反射坑长期存在 | 若迁移动机不强烈，选它 |
| **B 渐进混合** ⭐ | Tauri+React 壳，**Python 业务后端以 sidecar 保留** | 1.43 万行后端 + 1122 测试 + SQLite + 全部原生代码 | **约 2.5–4 人月** | 中：仅桥接层与内嵌 HWND 需适配 | **强烈推荐** |
| **C 完全重写** | 后端 → Rust，前端 → React | 仅数据 + 文档 + 业务规则思想 | **约 6–12 人月** | 高：原生层全部 windows-rs 重写，测试近乎重做 | 仅在有强 Rust 投入意愿时选 |

> 用户原话是「替换为 Tauri + React」。若「替换」指的是**界面与运行环境**，路线 B 完整满足且更稳；若指**连后端也必须是 Rust**，才需路线 C。本报告把 B 作为主推方案，C 作为备选方案给出要点，请按真实动机拍板（见 §10）。

### 1.4 迁移收益的真实成色（避免预期落差）

- ✅ **真实收益**：摆脱 pywebview + pythonnet 的 COM 反射地雷（`E_NOINTERFACE` 刷屏、monkey-patch `.NET WinForms` 的 `is_dark_theme`）、前端获得组件化/类型化/工程化、启动更快（Tauri 无 Python 解释器 + WebView2 预初始化开销）、未来跨平台有底座。
- ⚠️ **有限收益**：Windows 上 Tauri 用的**仍是 WebView2**（与 pywebview 的 edgechromium 后端同一个渲染引擎），**UI 渲染性能与内存不会有量级改善**；包体积缩小主要来自去掉 pythonnet/Python 运行时，但仍需带 Python sidecar（路线 B）或 Rust runtime（路线 C）。
- ❌ **不成立收益**：「跨平台」——PotPlayer、Everything、`D:\magicvideo`、HKCU 注册表、蓝牙 A2DP 全是 Windows 独占，跨平台的价值在本产品里很低。

---

## 2. 现状盘点（迁移基线）

### 2.1 技术栈与规模

- 主程序：Python 3.13.14 + pywebview 6.2.1（`gui="edgechromium"`, `private_mode=True`），入口 `run.py:56-68` → `app/main.py:44-101`。
- 前端：纯静态 HTML/CSS/JS，**无 `package.json`/Vite/TS/框架/CDN**；`index.html:168` 以 `app.js?v=0.1.9` 引入（缓存串跟随版本，见 `tests/test_docs.py:58-63`）。
- 依赖仅 8 个（`requirements.txt`）：`pywebview / pythonnet / pystray / Pillow / requests / psutil / comtypes / pycaw`。
- 无 CI/CD（无 `.github/workflows`），构建测试全靠本地脚本 + `AGENTS.md` 约定手工执行。

### 2.2 架构分层

```
┌─ web/ 前端（原生 JS，3941 行）── call(name,...args) ─┐
│                                                        │
├─ app/api.py（3383 行 js_api，约 124 方法）────────────┤  主窗口进程
│   ├─ 业务模块：importer/scanner/metadata/covers/…      │
│   └─ 原生模块：potplayer/embedded_player/bluetooth/…   │
├──────────────── SQLite WAL（D:\magicvideo\library.db）──┤  ← 进程间唯一总线
├─ app/watcher.py + tray.py + daemon.py（托盘守护进程）──┤  独立进程
└─ PotPlayer / Everything / 系统蓝牙 / 资源管理器 ───────┘  外部程序
```

**核心设计**：主窗口与守护是**两个独立进程，只通过 SQLite 通信**，无 socket/IPC（`app/db.py:3`, `app/db.py:246-308`）。跨进程 HWND 也外置到 `settings.embed_hwnd`（`app/embedded_player.py:156-161`）。这套「以 DB 为总线」的设计在迁移中**应原样保留**。

### 2.3 API 面（124 个方法，按类别）

| 类别 | 代表方法 | 数量级 | Tauri 侧处置 |
|---|---|---:|---|
| 数据查询/展示 | `get_stats` `get_media_files_page` `get_poster_wall` `get_media_tree` `get_history` | ~30 | 1:1 command |
| 播放器控制 | `play_file` `player_control` `player_speed` `player_adjacent` `embed_*` `find_subtitles` | ~17 | 1:1 command + 原生适配 |
| 看过的列表/追剧 | `update_watched` `rename_work` `watchlist_*` `sync_watched_*` | ~18 | 1:1 command |
| 导入/扫描/重定位 | `preview_import` `commit_import` `scan_now` `apply_relocate` `diagnose_library` | ~12 | 1:1 command |
| 封面 | `start_cover_fetch` `cover_data_uris` `set_cover` `choose_image_file` | ~8 | 部分交 Tauri 对话框 |
| 设置/备份/Obsidian/网页搜索/Everything | `save_settings` `export_backup` `obsidian_sync` `web_search` `everything_search` | ~30 | 1:1 command |
| 原生/窗口 | `open_panel` `open_url` `choose_directory` `open_bluetooth_settings` `start_daemon` | ~9 | **优先交 Tauri 插件** |

前端桥接极薄：`web/app.js:125-132` 的 `call(name, ...args)` → `window.pywebview.api[name]`；全仓**无 `evaluate_js` 反向调用**，Python→页面只通过 URL 参数 `?theme=` 注入（`app/main.py:10-22`）。这意味着**只要新桥接保持 `call(name,...args)` 语义，前端 132 处调用点可原样保留**——这是降低迁移成本的关键杠杆。

### 2.4 数据资产（完全解耦，可零改动复用）

- `D:\magicvideo\library.db`（11 表 + WAL）、`covers/`、`assets/covers/index.json`、`app/data/aliases_builtin.json`（离线词典）、`docs/知识积累/.../manifest.json`。
- schema 与迁移规则见 `app/db.py:29-214`（建表）、`app/db.py:311-337`（`_migrate()` 只 `ALTER ADD COLUMN`）、`app/config.py:93-164`（约 40 项默认配置）。
- 关键约束：**观看记录零 DELETE、只软删**（`deleted_at`/`dismissed_at`），`watch_progress` 是 `ON DELETE CASCADE`，因此绝不物理删 `media_files`。迁移必须原样保留这些语义。

### 2.5 原生依赖清单（迁移成败的关键）

| 能力 | 实现位置与机制 | 迁移处置 |
|---|---|---|
| PotPlayer 状态读取 | `app/potplayer.py:23-32,141-153` `SendMessageTimeoutW`+`SMTO_ABORTIFHUNG` 读 `WM_USER` 命令码 | 保留在 Python sidecar（复用 ctypes 代码）；路线 C 需 windows-rs 重写 |
| PotPlayer 内嵌 | `app/embedded_player.py:215-265` `SetParent`+样式改写+CSS 矩形换算 | **需适配**：Tauri 主窗口 HWND 要传给 sidecar；路线 C 全重写 |
| 蓝牙切默认设备 | `app/bluetooth.py:45-115` pycaw/comtypes WASAPI `IPolicyConfigVista` | 保留 sidecar；A2DP 断链无公开 API 的产品约束不变 |
| 回收站删除 | `app/file_ops.py:20-26,103-130` `SHFileOperationW(FOF_ALLOWUNDO)` | 保留 sidecar（安全语义完整）；Tauri 可用 `trash` crate 但需重建校验 |
| 标题栏主题 | `app/theme_native.py:89-123` monkey-patch `.NET BrowserForm.is_dark_theme` + `DwmSetWindowAttribute` | **Tauri 原生支持窗口主题**，直接删掉这段 pywebview 私有 hook，是净收益 |
| 单实例 | `app/single_instance.py:15-84` 命名互斥体 + `FindWindow` | 交 `tauri-plugin-single-instance` |
| 开机自启 | `app/autostart.py:11-56` winreg 写 HKCU Run | 交 `tauri-plugin-autostart` |
| 托盘 | `app/tray.py:23-70` pystray + Pillow 画图标 | 交 Tauri `TrayIcon` API |
| 独立工具窗口 | `app/panels.py:29-166` 3 个 pywebview 窗口 | 交 Tauri `WebviewWindow`（X 关闭改为 hide） |
| 文件对话框 | `app/api.py:2459/2746/2888` `create_file_dialog` | 交 `tauri-plugin-dialog`；注意删除 `Api._window`（`api.py:517-528` 的私有化原因正是 pywebview 反射） |
| shell open | `api.py:2580-2601` `webbrowser.open`（http/https 白名单） | 交 `tauri-plugin-shell`，**Rust 侧重做 scheme 白名单** |
| 进程管理 | `api.py:3230-3314` psutil | 保留 sidecar 或改 `sysinfo` crate |
| Everything | `app/everything.py:32-63,173-254` es.exe 子进程 / HTTP / 库内 LIKE 三级降级 | 保留 sidecar；外部工具依赖不变 |
| 守护进程 | `app/daemon.py:13-23` + `app/watcher.py:51-71` 每 3 秒轮询 | **建议原样保留为独立 Python 进程**（理由见 §5.5） |

---

## 3. 可行性逐项评估

### 3.1 可原样复用（低风险资产）

1. **全部用户数据**：SQLite 文件、封面、词典、Obsidian 笔记——位于仓库外，Rust/TS 只需打开同一 schema。
2. **业务算法与规则**：中文名匹配（`textmatch.py`）、季号折算（`importer._season_key`）、完成四阈值、黑名单两段式过滤、封面积累、观影报告区间估算、改名传播——这些是产品竞争力的核心，与 UI 框架无关，**不应重写**。
3. **1122 个测试表达的语义**：即使实现语言改变，「主题存 SQLite 不存 localStorage」「缓存键用数据指纹不用 mtime」「零 DELETE 软删除」「完成不回退」等断言是可直接继承的行为契约。
4. **CSS 与主题机制**：`style.css` 585 行 + `index.html:7-15` 首屏同步脚本 + CSS 变量双主题——React 下可 100% 平移。

### 3.2 必须重写（Tauri 化部分）

1. **前端视图层**：3941 行命令式 JS → 约 30–45 个 React 组件。57 处 `innerHTML`、813 处模板插值、`handleAction` 的 113 分支 switch（`app.js:2777-3687`）、3 个手写 Promise 模态（`app.js:222-387`）、20+ 全局状态对象——需声明式重构。
2. **桥接层**：`call()` 的实现从 pywebview 反射换成 Tauri `invoke` / sidecar RPC。
3. **壳层原生**：单实例/托盘/自启/对话框/shell/多窗口/标题栏主题由 Tauri 插件接管（见 §2.5）。
4. **打包链路**：`build_dist.py`(263 行) + `product.wxs`(85 行) + 安装验证脚本 → `tauri build` + NSIS/WiX 配置。
5. **测试体系**：前端契约断言（`tests/test_docs.py:53-63`）需换成前端测试；后端测试在路线 B 下**大部分保留**，路线 C 下全部重写。

### 3.3 硬骨头专题

**① PotPlayer 内嵌（最大技术风险）**。`SetParent(pot_hwnd, main_hwnd)` 把 PotPlayer 变为主窗口子窗口，并用 700ms 定时器持续重摆（`app.js:423-446` 的 `hostRect()` + `embed_sync`）。Tauri 窗口同样有 HWND，但获取方式不同（`tauri::Window` 的 `hwnd()` 或 `EnumWindows`）。路线 B 下把 Tauri 主窗口 HWND 写入 `settings.embed_hwnd`（现有跨进程通道）即可让 sidecar 的现有 `attach()` 代码继续工作——**这是路线 B 相对路线 C 的最大省力点**。路线 C 则需 windows-rs 重写 839 行（`potplayer.py` 470 + `embedded_player.py` 369）并复刻三处降级语义（`play()` 的 `fallback` 返回）。

**② 守护进程要不要一起搬？** 建议**不要**。守护每 3 秒轮询 PotPlayer、写进度/会话、处理完成判定与自动补 watched_list（`app/watcher.py:203-288`），已经稳定运行且与主进程通过 SQLite 解耦。把它留在独立 Python 进程，既避免迁移期两套进程模型同时变动，也复用 `daemon_auto_start`、HKCU 自启、`daemon_running`/`start_daemon` 等现成 API。路线 B 中它天然成为「Python sidecar 家族」的一员。

**③ 标题栏主题反而是净收益**。现有 `theme_native.py` 是因 pywebview 订阅 `SystemEvents.UserPreferenceChanged`、任何系统偏好变化都会把标题栏刷白而写的 monkey-patch（`theme_native.py:14-20,89-123`）。Tauri 原生支持 `set_theme` / `set_title_bar_style`，这段可整体删除——**「跟随软件主题而非系统主题」的产品决策需在 Tauri 侧重新实现，但实现量远小于现状**。

**④ 文件对话框与 `Api._window`**。`api.py:517-528` 把 Window 设成私有是为了躲 pywebview 的深度反射（公开持有会遍历 .NET 控件树抛 `E_NOINTERFACE`）。Tauri 没有这个反射问题，`attach_window` 可直接移除，三个 `choose_*` 方法改用 `tauri-plugin-dialog`——代码量净减少。

---

## 4. 三条路线详细设计

### 4.1 路线 A：维持现状

继续 pywebview 迭代，仅做前端工程化改良（如把 `app.js` 拆成 ES modules，仍由 pywebview 加载）。成本最低，但 COM 反射、`E_NOINTERFACE`、主题 monkey-patch 等结构性问题长期存在。适合「迁移动机不强烈」的情形。

### 4.2 路线 B：渐进混合（推荐）

**目标架构**：

```
┌───────────────────────────────────────────────────────────┐
│ Tauri 主进程（Rust）                                        │
│  · 窗口/多窗口(panels)  · TrayIcon  · single-instance       │
│  · autostart  · dialog  · shell open  · 窗口主题            │
│  · #[command] bridge(name, args) → JSON-RPC → Python       │
└───────────────┬──────────────────────────┬─────────────────┘
                │ invoke                    │ HWND 注入
┌───────────────▼─────────────┐            │
│ React 前端（Vite+TS）        │            │
│  · 14 视图组件               │            │
│  · call() 适配层             │            │
│  · 复用 style.css/主题机制   │            │
└───────────────┬─────────────┘            │
                │ invoke('bridge', {name,args})
┌───────────────▼──────────────────────────▼─────────────────┐
│ Python sidecar（保留 app/ 全部业务模块）                     │
│  · 薄 JSON-RPC over stdin/stdout（或 loopback HTTP）         │
│  · 复用 Api 的 124 个方法（去掉窗口相关）                     │
│  · PotPlayer/蓝牙/回收站/Everything ctypes 代码原样保留       │
├──────────────── SQLite WAL（D:\magicvideo\library.db）──────┤
│ 守护进程（原样保留：watcher + tray）                          │
└──────────────────────────────────────────────────────────────┘
```

**关键设计**：

1. **统一桥接命令**：Tauri 侧只暴露一个 `#[tauri::command] fn bridge(name: String, args: Vec<Value>) -> Value`，转发给 Python sidecar；前端 `call()` 实现替换成 `invoke('bridge', {name, args})`，132 处业务调用点**零修改**。这把「124 个方法逐个暴露」的工作压缩成「一个通用通道 + 一份方法白名单」。
2. **sidecar 进程**：Tauri 的 `tauri-plugin-shell` 支持随主程序启动并管理 sidecar（stdin/stdout 通信）。把现有 `Api` 类包一层 JSON-RPC dispatcher 即可，`app/` 业务模块无需改动。启动方式沿用 `app/runtime.py:30-46` 的源码/打包双模式经验。
3. **原生职责切分**：窗口、托盘、自启、对话框、单实例、shell、标题栏 → Tauri；PotPlayer/蓝牙/回收站/Everything/进程管理/守护 → sidecar。**切分边界清晰，两套代码不重叠**。
4. **内嵌 HWND 适配**：Tauri 启动时把主窗口 HWND 写入 `settings.embed_hwnd`（现有跨进程通道），sidecar 的 `embedded_player.attach()` 照旧读取——不需重写 SetParent 逻辑。
5. **数据零迁移**：`library.db`、封面、词典路径全部不变，`MAGIC_VIDEO_DATA_DIR > portable.txt > D:\magicvideo` 的解析逻辑保留。

**收益/代价**：省掉 1.43 万行后端重写、1122 测试重写、8 类原生能力 windows-rs 重写；代价是包内仍带 Python 运行时，且新增一层 RPC（开发与调试复杂度 + 少量延迟，本地通信可忽略）。

### 4.3 路线 C：完全重写（备选）

- 后端：`rusqlite`/`sqlx` 重建数据层；124 个方法拆成 Tauri commands；业务逻辑逐模块转 Rust。
- 原生：PotPlayer windows-rs、WASAPI COM 手写 GUID/vtable、`SHFileOperationW`、`DwmSetWindowAttribute`、registry、sysinfo。
- 测试：`cargo test` + `cargo nextest` 增量；前端 Vitest + RTL；`db_guard` 思想改为 Rust 路径守卫/依赖注入。
- 打包：`tauri.conf.json` + NSIS `installDirRegKey`（复刻「选路径生效 + 升级读回历史路径」）+ Tauri WiX 出 MSI。
- **仅当团队有长期 Rust 投入、且愿意接受数月功能冻结期时选它。**

---

## 5. 改造方案（以路线 B 为主线）

### 5.1 前端 React 化

| 现有 | 目标 | 要点 |
|---|---|---|
| `web/app.js:79-94` `VIEW_META` + `RENDERERS` | React Router 或 `useState` 条件渲染 14 视图 | 无历史路由包袱 |
| `setContent(innerHTML)`（57 处） | 组件树 + props | 删除 `esc()`/`dataset` 隐式契约 |
| `handleAction` 113 分支 switch（`:2777-3687`） | 各组件 handler + 自定义 hooks | 逻辑主体可提取复用 |
| 20+ 全局状态对象 | Context/Reducer 或 Zustand | `posterLoadSeq` 竞态守卫用 `useRef` 重建 |
| 3 个 Promise 模态（`:222-387`） | `createPortal` 组件 | 保留 FileReader/clipboard 逻辑 |
| 常驻/条件 interval（`:3909-3911,441,1844`） | `useEffect` + cleanup | 防 StrictMode 双注册 |
| `style.css` + `data-theme` | 原样复用 | 改受控主题按钮 |

建议先做一层 `call()` 兼容桥（`invoke('bridge',...)`），再按视图逐个组件化，最后才删旧 JS。

### 5.2 sidecar 桥接层

- 新增薄 RPC dispatcher：读取 stdin 的 `{id, name, args}` → 调用 `Api` 同名方法 → 写回 `{id, ok, result/error}`；复用 `Api` 现有方法，仅剔除 `attach_window`/`open_panel` 等窗口职责。
- 方法白名单：124 个方法逐个登记（防前端误调内部方法），与 `web/app.js` 的 132 处调用点做一致性测试。
- 守护进程共用同一 `app/` 代码，但作为独立进程启动，仍只经 SQLite 通信。

### 5.3 原生能力适配清单

| 事项 | 动作 |
|---|---|
| 单实例/自启/托盘/对话框/shell/多窗口 | 改用 Tauri 插件与 API，删除对应 Python 模块调用点 |
| 标题栏主题 | 用 Tauri `set_theme`，删除 `theme_native.py` 的 pywebview hook，保留「跟随软件主题」语义 |
| 内嵌播放器 | Tauri 主窗口 HWND → `settings.embed_hwnd` → 现有 `attach()` 照旧 |
| `api.py:2580-2601` open_url 白名单 | 在 Rust 侧重做 http/https scheme 校验（前端 URL 视为不可信） |
| 回收站删除 | 暂留 sidecar 的 `SHFileOperationW`，保留 `is_safe_video_path` 校验 |

### 5.4 工程设施迁移

- **打包**：`tauri build` 出 NSIS(.exe) 与 Tauri 内置 WiX 出 MSI；把 `product.wxs:8-16,35-45,63-64` 的三条硬规则（目录属性全大写、`RegistrySearch` 读回历史路径、`Secure=yes`）转写成 NSIS `InstallDirRegKey` / Tauri WiX 配置；用 `installer/verify_install_flow.py` 的验收流程（指定路径装→升级不传路径→卸载清理）作为新安装器验收标准。
- **测试**：路线 B 下后端 1122 测试**保留**（sidecar 仍 import `app/`），仅重写前端契约测试与新增桥接测试；`tests/db_guard.py` 的「禁连真实库」守卫继续生效。路线 C 下全部重写。
- **CI/CD**：从无到有建 GitHub Actions（Tauri 官方 Action），产出 artifact 与 Release。
- **版本真源**：`app/__init__.py:2` 迁移后改为 `Cargo.toml` + `tauri.conf.json` 的 `version`；`test_docs.py:23-44` 的版本一致性守护思想需延续。

---

## 6. 分阶段实施计划（路线 B）

| 阶段 | 目标 | 关键交付 | 验收标准 | 回滚 |
|---|---|---|---|---|
| P0 基线冻结 | 锁定行为契约 | 全量测试快照 + 关键流程录屏 | 1122 测试全绿 | 无需回滚 |
| P1 桥接打通 | Tauri 壳 + sidecar + 最小页面 | `bridge` 命令、1 个视图跑通 | `call('get_stats')` 返回真实数据 | 保留旧启动方式并行 |
| P2 壳层接管 | 单实例/托盘/自启/对话框/多窗口/主题 | Tauri 插件配置 | 对应 Python API 停用后功能等价 | 配置回滚 |
| P3 前端迁移 | 14 视图逐个 React 化 | 组件树 + 复用 CSS | 旧 JS 视图逐页下线、逐页验收 | 双前端并存期可切回 |
| P4 原生适配 | 内嵌播放器 HWND 通道、open_url 白名单 | `settings.embed_hwnd` 注入 | 内嵌播放/降级三路径实测 | 保留原 `play_external` 降级 |
| P5 打包安装 | NSIS/MSI + 升级路径继承 | 安装器 + 验证脚本 | 真机七步清单 + 升级读回路径 | 旧包可继续发 |
| P6 切换收尾 | 默认走 Tauri，移除 pywebview | 文档同步、测试全绿 | 完整回归 + 真机验收 | 打 tag 可回退 |

**里程碑建议**：P1 完成即可判定路线是否成立（Go/No-Go）；若 P1 桥接延迟或稳定性不佳，及时退回路线 A，避免沉没成本。

---

## 7. 工作量估算（1 人，±50%，仅供决策）

| 工作项 | 路线 B | 路线 C |
|---|---:|---:|
| 后端 Rust 化（含 124 命令、SQLite、业务模块） | 0（保留） | 12–20 周 |
| 8 类原生能力 windows-rs 重写 | 0（保留 sidecar） | 4–8 周 |
| 前端 React 化（3941 行 → TSX） | 3–5 周 | 3–5 周 |
| 桥接层 / sidecar RPC | 1–2 周 | 计入后端 |
| Tauri 壳 + 插件 + 主题 | 2–3 周 | 2–3 周 |
| 原生适配（内嵌 HWND / open_url） | 0.5–1 周 | 计入原生 |
| 打包 / 安装器 / CI | 1–2 周 | 2–4 周 |
| 测试（前端重写 + 桥接新增 / 后端保留 vs 全重写） | 2–3 周 | 8–16 周 |
| **合计** | **约 2.5–4 人月** | **约 6–12 人月** |

> 均为粗估，强依赖团队 React/Rust 熟练度与是否要求功能等价。路线 B 的核心价值是把「后端 + 测试 + 原生」这三座大山从关键路径上移除。

---

## 8. 风险登记册

| 风险 | 适用 | 概率 | 影响 | 缓解 |
|---|---|---|---|---|
| PotPlayer 内嵌在 Tauri 窗口下行为变化 | B/C | 中 | 高 | P1 先做 HWND 通道探针；保留 `play_external` 降级 |
| Tauri WebView2 与 pywebview 对本地资源加载差异 | B | 中 | 中 | 封面用 base64 data URI（`api.py:2649-2652` 已为此设计），不依赖 file:// |
| sidecar 生命周期/崩溃导致桥接失效 | B | 中 | 高 | 心跳 + 自动重启；启动失败降级提示而非白屏 |
| 1122 测试语义在新栈下无法等价表达 | C | 高 | 高 | 路线 B 直接保留；路线 C 先移植高价值 200–300 个 |
| 安装器升级路径继承规则丢失 | B/C | 中 | 高 | 复用 `verify_install_flow.py` 真机验收流程 |
| 前端私有 hook 误删导致主题反复变白 | B/C | 中 | 中 | 明确「跟随软件主题」语义，写前端契约测试 |
| 迁移期功能冻结过久导致用户流失 | C | 高 | 高 | 分阶段可回滚，P1 设 Go/No-Go |

---

## 9. 决策建议

1. **若目标是「界面现代化 + 摆脱 pywebview 的 COM 坑」** → 选**路线 B**。它完整交付 Tauri + React 的外观与工程化，同时把迁移风险压缩到可控范围，是投入产出比最高的选择。
2. **若目标是「技术栈纯 Rust 化 / 长期维护 5 年以上 / 团队愿意投入」** → 选**路线 C**，但请接受数月功能冻结与测试重写的现实，并严格分阶段。
3. **若迁移动机只是「听说 Tauri 更轻」** → 选**路线 A**。Windows 上两者都用 WebView2，UI 性能无本质差异；现有 pywebview 已稳定运行到 v0.1.9，不要为概念性收益承担重写风险。

---

## 10. 需要你拍板的问题

1. 这次「替换」的**真实动机**是什么？（界面工程化 / 摆脱 Python 运行时 / 包体积与启动速度 / 跨平台 / 团队技术栈统一）——动机不同，最优路线不同。
2. 是否接受**包内仍带 Python sidecar**（路线 B），还是**必须纯 Rust**（路线 C）？
3. 迁移期间能否接受**分阶段双栈并存**（旧版可继续用）？
4. 目标交付时间窗口与可投入人力？（决定 P1–P6 的节奏与是否做 C）

---

## 附录 A：证据索引（关键断言出处）

- 规模与版本：`app/__init__.py:2`、`requirements.txt`、`app/api.py:517-528`、`web/app.js:125-132`
- 窗口/主题/单实例：`app/main.py:10-22,44-101`、`app/theme_native.py:89-123`、`app/single_instance.py:15-84`
- 原生层：`app/potplayer.py:23-32,141-153`、`app/embedded_player.py:215-265`、`app/bluetooth.py:45-115`、`app/file_ops.py:103-130`
- 数据层：`app/db.py:29-214,246-337`、`app/config.py:18,21-51,93-164`
- 打包/安装：`build_dist.py:39-46,94-201,230-258`、`installer/product.wxs:8-16,35-45,63-64`、`installer/verify_install_flow.py:33-41,117-159,180-259`
- 测试：`run_tests.py:25,40-73`、`run_changed_tests.py:17-18,39-124,179-245`、`tests/base.py:41-91`、`tests/db_guard.py:64-84`、`tests/test_docs.py:53-63,116-128`
- 上次全量快照：`D:\magicvideo\test_last.json`（2026-11-20，1122/1122 全绿）
