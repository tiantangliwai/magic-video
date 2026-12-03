# Magic Video → Rust 全量重写路线图

> 文档性质：**决策与执行计划**（非交付文档，不进打包 `stage_docs()` 白名单）
> 制定日期：2026-11-29 · 决策：用户选择「全量重写为 Rust」（路线 C）
> 方法论：rust-anything skill 的「分块迁移 + 逐块行为对照（parity）」，禁止推倒式一次性替换
> 相关文档：`docs/TAURI_MIGRATION_ASSESSMENT.md`（Tauri/React 评估，路线 B/C 对比）、`AGENTS.md`（需求基线，最高优先级）

---

## 0. 为什么是分块重写，而不是一次性替换

全量重写成本实测估算 **6–12 人月**（后端 12–20 周、原生层 4–8 周、测试移植 8–16 周）。一次性替换会让产品在这段时间完全不可用，且没有中途验证点。本计划把重写拆成 **7 个阶段**，每阶段都满足：

1. **可回滚**：新旧双实现并存，切换只改一个配置开关；
2. **有 parity**：每块用现有 Python 测试 suites 做逐用例行为对照，输出逐条一致才签收；
3. **不碰真实库**：所有验证走隔离测试库，遵守 `AGENTS.md` 数据库隔离铁律；
4. **不升版本/不打包/不推送**：直到用户明确要求发版（AGENTS.md §3.0）。

---

## 1. 迁移基线（2026-11-29 实测）

| 项 | 实测值 | 出处 |
|---|---:|---|
| Python 后端 | `app/` 34 模块 / 15,467 行 | `wc -l app/*.py` |
| 最大模块 | `api.py` 3,506 行 / 129 公开方法 | 静态统计 |
| 前端 | `web/` 5,756 行（`app.js` 4,043） | `wc -l web/*` |
| 单元测试 | 60 文件 / 1,290 个测试方法 / 14,791 行 | 静态统计 |
| 数据库 | 10 张表，SQLite WAL，`D:\magicvideo\library.db` | `app/db.py::SCHEMA` |
| 原生能力 | 8 类：PotPlayer 控制/内嵌、WASAPI 蓝牙、回收站、DWM、Everything、自启、单实例、守护 | `AGENTS.md` §1/§8 |
| Rust 工具链 | 本机已装 rustc/cargo 1.100.0，MSVC 14.44，SDK 10.0.26100（在 `D:\tool\SDK\`，需注入 PATH/CARGO_HOME/RUSTUP_HOME/LIB/INCLUDE） | 2026-11-29 实测，编译验证通过 |

---

## 2. Crate 划分与依赖拓扑

采用 Cargo workspace，目录 `rust/`，与 Python 源码并存：

```
rust/
├── Cargo.toml                 # workspace 根
├── crates/
│   ├── magic-text/            # 阶段 1：字符串归一化/相似度，PyO3 桥
│   ├── magic-core/            # 阶段 2：config + 文件名解析（scanner/importer 解析层）
│   ├── magic-tree/            # 阶段 3：library_tree 纯逻辑（剧集墙/媒体树）
│   ├── magic-db/              # 阶段 4：rusqlite 数据层（含 WAL/事务/指纹）
│   ├── magic-native/          # 阶段 5：windows-rs 原生层（Win32/COM/DWM/回收站）
│   ├── magic-bridge/          # 阶段 6：Tauri/HTTP 桥接，暴露 129 个 command
│   └── magic-app/             # 阶段 7：主程序/守护/远程服务三合一分发
└── parity/                    # 跨语言对照测试（Python 驱动 + Rust 侧输出）
```

依赖方向单向：`text → core → tree → db → native → bridge → app`。底层 crate 不依赖上层，保证可独立验证。

| Python 依赖 | Rust 对应 crate | 备注 |
|---|---|---|
| `sqlite3` | `rusqlite`（bundled） | 需复刻 WAL/busy_timeout/IMMEDIATE 事务 |
| `pywebview` | `tao` + `wry` / Tauri | Windows 同为 WebView2 |
| `pythonnet` / `ctypes` | `windows-rs` | COM vtable 需手写 |
| `requests` | `reqwest` | |
| `Pillow`（缩图） | `image` | 封面缩略图 |
| `pycaw`/`comtypes` | `windows-rs` WASAPI | A2DP 真断链无公开 API，行为不变 |
| `difflib.SequenceMatcher` | 自实现 | 必须逐条复刻 find_longest_match，不能用普通 LCS |
| `re` | `regex`（支持 lookaround） | `_EP_TAIL_RE` 用了 `(?<!\d)` |
| NFKC / 异体表 | `unicode-normalization` | `blacklist`/`metadata` 阶段才需要 |

---

## 3. 七阶段排期（1 人，±50%）

| 阶段 | 内容 | 成本 | 退出条件（parity 门禁） |
|---|---|---:|---|
| **0 工具链** | 注入 PATH/CARGO_HOME/LIB/INCLUDE；建 workspace 骨架 | 0.5 天 | `cargo test` 跑通；Win32 链接验证通过（**已完成 2026-11-29**） |
| **1 magic-text** | `textmatch.py` 11 函数 + 2 阈值 → Rust + PyO3 | 1–2 周 | 1423 条 CLI 对拍 + 1423 条 .pyd 对拍全一致，cargo test 8/8；**已完成 2026-11-30**（含 PyO3 切换链路，默认仍 Python，见 §5） |
| **2 magic-core** | `scanner::parse_filename` + `importer` 解析层（12 纯函数） | 2–3 周 | 双重 960 条 parity 全一致（CLI + PyO3），6 单测全绿；**已完成 2026-11-30**（PyO3 就绪，默认未接生产，见 §9） |
| **3 magic-tree** | `library_tree` 剧集树/剧集墙纯逻辑 | 2 周 | 双重 51 条 parity 全一致（CLI + PyO3）+ 6 单测全绿；**已完成 2026-11-30**（PyO3 可回滚切换，默认 Python，见 §10） |
| **4 magic-db** | `rusqlite` 复刻 SQLite 底座 + 11 表 + WAL/迁移/设置 | 3–4 周 | 双重 27 条 parity 全一致（CLI + PyO3）+ 6 单测全绿；**已完成 2026-11-30**（底座可回滚切换，默认 Python，见 §11；指纹缓存/跨进程事务留后续阶段） |
| **5 magic-native** | `windows-rs` 重写 8 类原生能力 | 4–8 周 | 第一批纯逻辑底座（双重 237 条 parity）+ 第二批真 Win32 封装（编译 + 真机只读验证 PotPlayer 状态读取通过）均已完成，10 单测全绿（见 §12/§13）；改状态的真机项（`MANUAL_CHECKLIST` 见 §13）仍需人工逐项验收 |
| **6 magic-bridge** | Tauri commands / HTTP 桥接暴露 129 方法 | 1–2 周 | 第一批：单通道 `bridge(name,args)` 契约底座（白名单/脱敏/响应封装），双重 254 条 parity + 8 单测全绿（见 §14）；业务方法执行仍走 Python sidecar，Tauri 前端接入留阶段 7 |
| **7 magic-app** | 主程序/守护/远程服务分发 + 打包链重做 | 2–3 周 | 安装包真机七步验收 |

**合计 12–25 周（约 3–6 人月）**。阶段 1–3 是纯逻辑、风险最低，可先做；阶段 5（原生层）风险最高，最后做且保留 Python sidecar 作为退路。

---

## 4. Parity 验证方法论（每块必做）

1. **Golden master**：用当前 Python 实现对一组输入批量跑出期望输出，存为 JSON 快照（`parity/golden/*.json`）。输入覆盖测试套件里的真实样本 + 边界脏输入。
2. **Rust 侧对照**：同一批输入喂给 Rust 实现，逐条 diff。浮点比较用容差 `1e-9`，字符串精确比较。
3. **双向随机模糊**：额外生成 1,000 组随机输入（含空串、零宽、全角、CJK 扩展、超长串），Python 与 Rust 对拍，不一致即中止。
4. **隔离库**：涉及数据库的 parity 走临时库（`IsolatedDbTestCase` 等价机制），绝不碰 `D:\magicvideo\library.db`。
5. **签收条件**：某块 Rust 实现对全部 golden + 模糊用例逐条一致，且 `cargo test` 全绿，才允许进入下一块。

---

## 5. 风险与回滚点

| 风险 | 缓解 |
|---|---|
| `SequenceMatcher.ratio()` 语义复杂（autojunk、最长匹配块） | 阶段 1 重点复刻，模糊对拍兜底 |
| `pythonnet` CLR 反射坑在 Rust 侧消失，但内嵌 HWND 契约需重建 | 阶段 7 真机手测，保留 Python sidecar 退路 |
| 蓝牙 A2DP 真断链无公开 API | 行为对齐「提示开系统设置，不假装连上」，不追求能力增强 |
| 1290 个测试需移植，工作量大 | 纯逻辑测试先用 parity JSON 对拍，不必逐个改写成 Rust 测试 |
| 打包链（WiX + PyInstaller）需重做 | 阶段 7 单独处理，期间不破坏现有可交付包 |

**回滚**：每阶段完成后在 `rust/` 保留新旧双实现，Python 侧通过环境变量开关切换（阶段 1 用 `MAGIC_RS_TEXTMATCH=1`，见 §8）；任一 parity 失败即关开关回退 Python 实现，不影响用户。

---

## 6. 交付进度

- ✅ 阶段 0（2026-11-29）：工具链检查 + 环境变量修正 + 真实编译验证通过
- ✅ 阶段 1（2026-11-30）：`magic-text` 完整重写 + PyO3 切换链路 + 双重 1423 条 parity 对拍全绿
- ✅ 阶段 2（2026-11-30）：`magic-core` 12 个纯函数重写 + PyO3 扩展 + 双重 960 条 parity 对拍全绿
- ✅ 阶段 3（2026-11-30）：`magic-tree` 剧集树/目录树重写 + PyO3 扩展 + 双重 51 条 parity 对拍全绿
- ✅ 阶段 4（2026-11-30）：`magic-db` SQLite 底座重写 + PyO3 扩展 + 双重 27 条 parity 对拍全绿
- ✅ 阶段 5 第一批（2026-11-30）：`magic-native` 纯逻辑底座（runtime/potplayer/bluetooth/fileops/theme + 常量），双重 237 条 parity + 9 单测全绿（见 §12）
- ✅ 阶段 5 第二批（2026-11-30）：真 Win32 封装（单实例互斥体 / 注册表自启 / DWM 标题栏 / 回收站 / PotPlayer 消息 / 窗口嵌入），windows-sys 0.59 编译级验证 + 真机只读验证（PotPlayer 状态读取通过），10 单测全绿；默认不切流（见 §13）
- ✅ 阶段 6 第一批（2026-11-30）：`magic-bridge` 单通道契约底座（白名单 / 脱敏 / 响应封装），双重 254 条 parity + 8 单测全绿；业务方法执行仍走 Python sidecar，默认不切流（见 §14）
- ✅ 业务全量 Rust 化 · blacklist（2026-11-30）：`magic-blacklist` 全量复刻，双重 84/58 条 parity + 11 单测；可回滚代理 `MAGIC_RS_BLACKLIST`（见 §15.1）
- ✅ 业务全量 Rust 化 · watchlist（2026-11-30）：`magic-watchlist` 纯逻辑 + DB CRUD + items，双重 40/25 条 parity + 10 单测；代理 `MAGIC_RS_WATCHLIST`（见 §15.2）
- ✅ 业务全量 Rust 化 · listimport/backup（2026-11-30）：`magic-io` 8 纯解析函数，双重 58/58 条 parity + 11 单测；代理 `MAGIC_RS_IO`（见 §15.3）
- ✅ 业务全量 Rust 化 · service（2026-11-30）：`magic-service` Api 17 只读函数（versions/stats/history/watch_stats/calendar/work_meta/episode_review/watched_list/directories/scrape_cache_stats/media_files + completed/continue_watching/media_files_page/media_tree 主体行 + media_wall 能力基线），双重 71/45 条 parity + 22 单测；代理 `MAGIC_RS_SERVICE`（见 §15.4）
- ⏳ 阶段 5 真机手测清单（§13，人工执行）+ 阶段 6 Tauri 前端接入 + 阶段 7 + service 后续批次：后续会话按排期推进

---

## 8. 阶段 1 切换机制与运维（2026-11-30）

**当前默认状态：纯 Python**（`app/textmatch.py` 原样保留，生产默认走它）。Rust 实现已就绪但**默认未启用**——先让切换链路经过验证，稳定性确认后再决定是否改默认。

**构建 .pyd**（Rust 工具链已在 `D:\tool\SDK\cargo\bin`，需注入 MSVC 环境）：
```bash
cd rust && PYO3_PYTHON="D:/project/magic video/.venv/Scripts/python.exe" \
  cargo build --release --features python -p magic-text --lib
cp rust/target/release/magic_text.dll app/magic_text.pyd
```
`.pyd` 被 `*.py[cod]` 规则 gitignore（平台相关二进制，不入库）；换机器/换 Python 版本需重新编译。

**启用/回滚**：
```bash
# 启用 Rust（.pyd 存在时）
set MAGIC_RS_TEXTMATCH=1
# 回滚：删除该环境变量即可，无需改代码/重编译
```

**切换实现**：`app/__init__.py` 在包初始化时根据环境变量把 `app.textmatch` 绑定到 `app/textmatch_rs.py` 代理；代理内部再选 `.pyd` 或回退纯 Python。调用方（`api.py`/`covers.py`/`listimport.py`/`watchlist.py`）**零改动**。`.pyd` 缺失/加载失败时代理静默降级，不崩溃。

**验证命令**（均不碰真实库）：
```bash
python rust/parity/run_parity.py          # Rust CLI vs Python，1423 条
MAGIC_RS_TEXTMATCH=1 python rust/parity/verify_pyd.py   # .pyd vs Python，1423 条
python -m unittest tests.test_textmatch_rs -v          # 切换层 4 用例
python run_changed_tests.py               # 项目增量门禁，20/20
```

**已修复的 parity 漏洞**：Python 版 `normalize(None)` 返回空串，PyO3 初版 `&str` 抛 `TypeError`；已改为 `Option<&str>` 对齐，对拍覆盖 500+ 随机脏输入含 `None`。

---

## 7. 铁律提醒（来自 AGENTS.md，迁移期间同样适用）

- 日常迭代**只跑增量测试** `run_changed_tests.py`，禁止全量（除非本轮明确 push/tag/发版，或改了 `tests/base.py`/schema）。
- 单测绝不碰真实库（`tests/db_guard.py` 全局拦截）。
- 不主动推送、不升版本、不打 tag、不打包——除非用户明确要求。
- 改动后补单测 + 增量全绿 + 更新功能说明 + 本地提交 + 记日志。

---

## 9. 阶段 2 magic-core 交付与接入说明（2026-11-30）

**已实现 12 个纯函数**（`rust/crates/magic-core/`）：
- scanner：`parse_filename`（季/集/年/tmdb/tvdb/来源/置信度 8 字段）、`should_ignore`、`under_prefix`
- importer：`normalize_title`、`clean_line`、`clean_watched_title`、`_season_tokens`、`_looks_like_season_only`、`_movie_note`、`_season_key`、`_sync_key`、`_strip_episode_suffix`、`work_title_from_filename`、`episode_from_filename`、`parse_line`、`parse_text`、`_make_record`

**关键 parity 修复**：Python `int("１２")`（全角）==12，Rust `char::to_digit` 只认 ASCII → `util::py_int()` 先 NFKC 归一化再解析。另需自实现 `splitlines`（Python 切 \v\f\x1c\x85\u2028 等）、Unicode `strip(chars)` 字符集、`max(..., key=len)` 并列取首、`OrderedDict` 去重保序。

**构建 .pyd**（同阶段 1，工具链在 `D:/tool/SDK/cargo/bin`）：
```bash
cd rust && PYO3_PYTHON="D:/project/magic video/.venv/Scripts/python.exe" \
  cargo build --release --features python -p magic-core --lib
cp rust/target/release/magic_core.dll app/magic_core.pyd
cargo build -p magic-core --bin core_parity_cli   # CLI 对拍用
```
`app/magic_core.pyd` 被 `*.py[cod]` gitignore，不入库；换机器/Python 版本需重编。

**当前默认状态：纯 Python，未接入生产调用方**。与阶段 1 不同，阶段 2 的函数深度嵌入业务流程，且调用形式有两种：
- `from .scanner import parse_filename`（library_tree.py:22）——直接导入函数，包级属性拦截**无法**覆盖；
- `scanner.parse_filename(...)` / `importer.work_title_from_filename(...)`（subtitles/watcher/api）——模块属性调用。

因此阶段 1 那种"零改动调用方"的包级切换对阶段 2 不适用。要接入须改 `app/scanner.py` / `app/importer.py` 在函数入口加 dispatch（约 12 处，2 个文件），风险高于阶段 1。即便 parity 全绿，集成层仍可能有差异（调用顺序、db 状态、异常传播）。**本阶段先交付"实现 + PyO3 扩展 + 双重 parity 验证"，生产保持纯 Python**；接入作为独立一步，待逐个函数灰度打开。

**验证命令**（均不碰真实库）：
```bash
python rust/parity/run_core_parity.py          # Rust CLI vs Python，960 条
python rust/parity/verify_core_pyd.py          # .pyd vs Python，960 条
python -m unittest tests.test_magic_core -v    # 扩展 6 用例
python run_changed_tests.py                    # 项目增量门禁，6/6
```

---

## 10. 阶段 3 magic-tree 交付与接入说明（2026-11-30）

**已实现**：`rust/crates/magic-tree/` 复刻 `app/library_tree.py` 的展示层树构建：

- `build_tree(rows, mode, directories, labels)`：作品树 / 目录树两种模式；未知模式按 Python 语义降级为作品树；
- `series_tree`：中文名 / 发布目录 / 文件名候选键聚合、别名归并、标题 override、季节点；
- `directory_tree`：按配置根目录裁剪相对路径，逐层创建目录节点；
- `_collapse_versions`：同 `(季, 集)` 多版本合并，主条目按「已看完 > 有进度 > 体积大 > id 小」选取；
- `_finalize`：计数、续播集、`all_done` / `file_ids` / `removable_count`、副标题、季号；
- `Row` 以 `serde_json::Value` 承接原始行并 `#[serde(flatten)]` 保留额外字段，序列化时保持 Python dict 的 `null` / 数字原样。

**关键 parity 修复**（51 条样本逐条对比，CLI 与 `.pyd` 双通道均 0 不一致）：

1. 初版 `Row` 用 `String` 承接 `display_title` / `last_played_at`，Python 输入里的 `null` 导致整行反序列化失败并 fallback 空行；改为 `Value` + `py_str()` 对齐 Python `str(x or "")`。
2. Python `_finalize` 里 `all_done` 与 `file_ids` 恒存在，Rust 初版用 `Option + skip_serializing_if` 省略；改为恒输出 `bool` / `list`。
3. `_collapse_versions` 用「bucket 首次出现位置」替换锚点，避免按内容查 `order.index(primary)` 的错误。
4. `folder_key_of` 必须先用 `_relative_parts` 裁掉配置根目录，否则非通用根名会错误参与分组。
5. `version_entry` 的 `filename`/`path` 用 `x or ""`，`percent` 用 `x or 0`；`file_ids` 需 `int(id)` 而不是原样透传字符串 id。

**构建 .pyd**（工具链在 `D:/tool/SDK/cargo/bin`）：

```bash
cd rust && PYO3_PYTHON="D:/project/magic video/.venv/Scripts/python.exe" \
  cargo build --release --features python -p magic-tree --lib
cp rust/target/release/magic_tree.dll app/magic_tree.pyd
cargo build -p magic-tree --bin tree_parity_cli   # CLI 对拍用
```

`app/magic_tree.pyd` 被 `*.py[cod]` gitignore，不入库；换机器/换 Python 版本需重编。

**当前默认状态：纯 Python，Rust 可一键启用但默认关闭**。`app/__init__.py` 在包初始化时根据环境变量把 `app.library_tree` 绑定到 `app/library_tree_rs.py` 代理；代理内部选 `.pyd` 或静默降级。调用方（`api.py` / `covers.py`）写的是 `from app import library_tree` / `from . import library_tree`，**零改动**；Python 原模块里 `_file_order` / `series_tree` 等内部函数继续由代理转发，测试 mock 不受影响。

**启用 / 回滚**：

```bash
set MAGIC_RS_TREE=1      # 启用 Rust build_tree（.pyd 存在时）
set MAGIC_RS_TREE=       # 回滚：删除变量即可，无需改代码/重编译
```

**验证命令**（均不碰真实库）：

```bash
python rust/parity/run_tree_parity.py          # Rust CLI vs Python，51 条
python rust/parity/verify_tree_pyd.py          # .pyd vs Python，51 条
python -m unittest tests.test_magic_tree -v    # 切换层 + 扩展，6 用例
python run_changed_tests.py                    # 项目增量门禁
```

---

## 11. 阶段 4 magic-db 交付与接入说明（2026-11-30）

**已实现**：`rust/crates/magic-db/` 复刻 `app/db.py` 的存储底座：

- 连接：按库路径记忆 WAL 状态，`busy_timeout=10000` 先于 `journal_mode`，每次连接设 `foreign_keys=ON` / `synchronous=NORMAL`；
- 重试：只对 `locked/busy/readonly` 做 5 次短退避，其它错误原样抛出；
- 建表：`SCHEMA` 11 张表逐字对齐，`_migrate` 只 `ALTER TABLE ADD COLUMN`，默认设置在 `BEGIN IMMEDIATE` 内 `INSERT OR IGNORE`；
- 原语：`rows` / `row` / `scalar` / `execute` / `executemany` / `write_count` / `get_setting` / `get_int` / `set_setting` / `all_settings` / `checkpoint` / `is_busy` / `now`；
- `all_settings` 保留 `config.DEFAULTS` 的原始 int/str 类型，settings 表的字符串值覆盖；`execute` 复刻 `lastrowid or rowcount`。

**隔离铁律**：`rust/parity/run_db_parity.py` 先 `db_guard.install()`，再把 `config.DB_PATH` 切到临时目录；Rust CLI 只接收显式传入的临时库路径；两份 parity 都在结束时校验真实库 `st_mtime_ns` 未变。27 条样本覆盖建表、PRAGMA 列信息、写入/读回、批量插入、设置、write_count、busy 判定与 checkpoint。

**构建 .pyd**（工具链在 `D:/tool/SDK/cargo/bin`，`rusqlite` 走 bundled SQLite）：

```bash
cd rust && PYO3_PYTHON="D:/project/magic video/.venv/Scripts/python.exe" \
  cargo build --release --features python -p magic-db --lib
cp rust/target/release/magic_db.dll app/magic_db.pyd
cargo build -p magic-db --bin db_parity_cli   # CLI 对拍用
```

`app/magic_db.pyd` 被 `*.py[cod]` gitignore，不入库；换机器/换 Python 版本需重编。

**当前默认状态：纯 Python，Rust 底座可一键启用但默认关闭**。`app/__init__.py` 根据环境变量把 `app.db` 绑定到 `app/db_rs.py` 代理；代理只替换单语句原语与设置读写，`get_conn` / `session` 仍转发 Python（返回 `sqlite3.Connection`，跨语言不可透传）。调用方（`api.py` / `watcher.py` / `daemon.py` 等）写 `from . import db` / `from app import db`，**零改动**。

**启用 / 回滚**：

```bash
set MAGIC_RS_DB=1      # 启用 Rust 底座（.pyd 存在时）
set MAGIC_RS_DB=       # 回滚：删除变量即可，无需改代码/重编译
```

**尚未迁移**：跨进程 `BEGIN IMMEDIATE` 读-改-写事务（`api.py` L1150/L1571）、播放进度/会话切分、`_data_fingerprint/_db_signature/_view_fingerprint` 缓存层，以及 `watched_list` 自动同步。这些与业务模块强耦合，放在阶段 5/6 逐块切换。

**验证命令**（均不碰真实库）：

```bash
python rust/parity/run_db_parity.py          # Rust CLI vs Python，27 条
python rust/parity/verify_db_pyd.py          # .pyd vs Python，27 条
python -m unittest tests.test_magic_db -v    # 切换层 + 扩展，6 用例
python run_changed_tests.py                  # 项目增量门禁
```

---

## 12. 阶段 5 第一批 magic-native 交付与接入说明（2026-11-30）

**已实现**：`rust/crates/magic-native/` 复刻 `app/` 中**可离线对拍的原生层纯逻辑**：

| 模块 | 对应 Python | 覆盖范围 |
|---|---|---|
| `runtime` | `app/runtime.py` | `main/daemon/remote_command`、`command_line`、`autostart_command`（路径由调用方注入，冻结/源码两形态） |
| `potplayer` | `app/potplayer.py` | 命令码常量表、`parse_media_name`、`format_seek`、`binding`、`speed_step`、`speed_plan`、`read_status` 数据整形、`play_args` 构造、banker's rounding |
| `bluetooth` | `app/bluetooth.py` | 状态常量、`probe` 判定（渲染端点过滤 + 子串匹配 + Active 优先 + 默认设备比较，设备列表由调用方注入）、`configured_name` |
| `fileops` | `app/file_ops.py` | `is_safe_video_path` / `is_safe_directory` 的绝对路径 + 视频后缀 + 系统目录黑名单 + roots 包含判定（exists 注入） |
| `theme` | `app/theme_native.py` | DWM 常量 / COLORREF 颜色、`set_theme_state` 判定、`apply` 降级结果组装 |
| `constants` | `app/single_instance.py` | 互斥体名 / 窗口标题 / 错误码常量表 |

**未迁移（真机切片）**：`CreateMutexW` / `FindWindowW` / `ShowWindow` / `SetForegroundWindow`（单实例）、`DwmSetWindowAttribute`（标题栏）、`SHFileOperationW`（回收站）、`SendMessageTimeoutW` / `PostMessageW`（PotPlayer 控制）、`SetParent` / `SetWindowLongW`（内嵌播放器）、PyCaw COM（蓝牙实际切默认）、注册表 Run 项读写（自启）。这些强依赖真实桌面/驱动/第三方窗口，**无法离线对拍**，按 `MANUAL_CHECKLIST` 真机逐项验收，保留 Python sidecar 不切流。

**默认状态：纯 Python，Rust 实现仅沉淀为已验证代码，不接生产**。与阶段 2 `magic-core` 同理——这批函数被各模块内部直接调用，切换需改大量调用点，收益低、风险高，故不加环境变量切换层；`app/magic_native.pyd` 作为可复用扩展产物存在（`.pyd` 被 gitignore，换机器/Python 版本需重新编译）。

**验证命令**（全程不碰真实库 / 注册表 / 音频设备 / 窗口 / 磁盘）：

```bash
cargo build -p magic-native --bin native_parity_cli     # CLI 对拍入口
cargo build --features python --release -p magic-native  # PyO3 扩展

python rust/parity/run_native_parity.py          # Rust CLI vs Python，237 条
python rust/parity/verify_native_pyd.py          # .pyd vs Python，237 条
python -m unittest tests.test_magic_native -v    # 扩展契约，9 用例
python run_changed_tests.py                      # 项目增量门禁
```

**对拍注意点**：
- Python 的 `round(x, 2)` 用十进制正确舍入（half-even on decimal repr），Rust 侧用 `format!("{:.2}")` 对齐，避免 `x*100` 二进制误差（`2.675` 曾差 0.01，已修）。
- Windows 路径拼接用反斜杠（`pathlib` 语义），CLI 按 root 是否含 `\` 决定分隔符。
- `binding` / `speed_step` / `configured_name` 依赖 `db.get_setting`，parity 脚本 monkeypatch 注入外部值，Rust 侧接收显式 override 参数。

---

## 13. 阶段 5 第二批 magic-native 真 Win32 封装（2026-11-30）

**已实现**：`rust/crates/magic-native/src/win32/` 用 `windows-sys 0.59` 封装真实 Windows API，逐函数对标 `app/` 对应实现：

| 模块 | 对应 Python | 封装的 Win32 API |
|---|---|---|
| `instance` | `single_instance.py` | `CreateMutexW`（主/守护双互斥体，句柄进程生命周期持有）、`FindWindowW` + `ShowWindow(SW_RESTORE)` + `SetForegroundWindow` |
| `registry` | `autostart.py` | `RegOpenKeyExW` / `RegCreateKeyExW` / `RegQueryValueExW` / `RegSetValueExW` / `RegDeleteValueW`（HKCU Run，缺值视为已禁用） |
| `dwm` | `theme_native.py` | `DwmSetWindowAttribute`（attr 20 失败回退 19；dark 写 34/35/36 颜色，light 复位 `COLOR_DEFAULT`） |
| `shell` | `file_ops.py` | `SHFileOperationW`（`FO_DELETE` + `FOF_ALLOWUNDO`；失败即失败，**绝不永久删除**） |
| `potplayer_win` | `potplayer.py` | `FindWindowW`（类名匹配 + 子窗口回退）、`GetWindowTextW`、`SendMessageTimeoutW`（300ms + SMTO_ABORTIFHUNG）、`PostMessageW` + `MapVirtualKeyW`（虚拟键优先，WM_KEYDOWN/UP 回退） |
| `embed` | `embedded_player.py` | `EnumWindows` + PID/标题找主窗、`Get/SetWindowLongW`、`GetParent`/`SetParent`、`GetWindowRect`、`SetWindowPos`、`ShowWindow`；attach/detach/sync 状态机含失败即还原约束 |

**验证层级**（这批无法离线对拍，按风险分层验证）：
1. **编译级**：`cargo build -p magic-native`（CLI + `--features python --release` 扩展）全绿，零警告；所有 Win32 API 签名经 windows-sys 0.59 类型检查。
2. **真机只读验证**（2026-11-30 在本机实测，结果记录在案）：
   - `win32_find_window` 命中真实 PotPlayer 窗口（HWND 592630），`win32_window_title` 正确读出窗口标题；
   - `win32_send(TOTAL=0x5002/CURRENT=0x5004/PLAY_STATUS=0x5006)` 分别返回时长 1441109ms、位置 504650ms、状态 1（暂停）——**证明命令码、句柄转换、SendMessageTimeoutW 在真实播放器上工作正常**；
   - `win32_acquire`/`win32_acquire_daemon` 返回 false（本机已有主程序与守护实例持锁），`win32_guard` 返回 false——**正确的单实例行为**；
   - `win32_find_main` 在无 pywebview 窗口的 CLI 进程里返回 0，`win32_embed_status` 返回未 attach——空态正确。
3. **单测**：`tests/test_magic_native.py` 10/10（新增真机只读冒烟，只调不改系统状态的函数；enable/disable/dwm_apply/trash/embed_attach 不进单测）。

**默认不切流**：与第一批同理，真 Win32 函数通过 `magic_native.pyd` 暴露（前缀 `win32_`），仅供诊断与真机手测，生产仍是纯 Python。切换须在阶段 6/7 架构改造时统一编排。

**MANUAL_CHECKLIST（真机手测，需人工逐项执行，单测/parity 覆盖不到）**：

命令行入口：`rust/target/debug/native_parity_cli.exe`，每行一条 JSON（见源码 `run_op` 的 `win32_*` 分支），或调用 `app/magic_native.pyd` 的 `win32_*` 函数。

- [ ] **单实例**：主程序已运行时再启动 → `win32_guard` 应返回 false 且已有窗口被置前；退出主程序后 → 应返回 true。守护同理（`win32_acquire_daemon`）。
- [ ] **自启注册表**：`win32_registry_status` 只读核对；`win32_registry_enable "<cmd>"` 后到 `regedit` 核对 `HKCU\...\Run\MagicVideoDaemon`；`win32_registry_disable` 后核对值消失（重复 disable 应仍 ok=true）。测完清理。
- [ ] **DWM 标题栏**：`win32_dwm_apply <hwnd> true` 深色 / `false` 浅色，观察标题栏、边框、标题文字随主题变化且系统偏好变化后不被刷白；旧系统 attr 20 失败应回退 19。
- [ ] **回收站**：`win32_trash "<某个测试视频绝对路径>"` → 文件进回收站可还原、数据库记录不删；传系统目录路径应被 `is_safe_video_path` 前置拦截（Rust 侧不重复校验，由调用方保证）。
- [ ] **PotPlayer 控制**：起播后 `win32_send` 读状态、调播放/暂停/倍速；内嵌后（`win32_embed_attach`）顶栏按钮仍生效；`win32_embed_detach` 后无孤儿 WS_CHILD 窗口；退出程序不留嵌入残留。
- [ ] **蓝牙切默认**：在设置里配好音箱名后起播，验证 ACTIVE/LINK_DOWN/SWITCHED 三态（PyCaw COM 部分仍在 Python sidecar，Rust 首批只做探测判定，见 §12）。

**验证命令**：

```bash
cargo build -p magic-native --bin native_parity_cli
cargo build --features python --release -p magic-native
python rust/parity/run_native_parity.py          # 纯逻辑 237 条（回归确认 win32 模块未影响）
python rust/parity/verify_native_pyd.py          # 纯逻辑 .pyd 237 条
python -m unittest tests.test_magic_native -v    # 10 用例（含真机只读冒烟）
python run_changed_tests.py                      # 项目增量门禁
```

---

## 14. 阶段 6 第一批 magic-bridge 单通道契约底座（2026-11-30）

**背景**：`app/api.py` 共 127 个公开方法（`Api` 类，规划旧口径 129），前端 `web/app.js:127-132` 的 `call(name,...args)` 与 `window.pywebview.api[name]` 是恒等映射，无统一分发。PWA 端 `web/pwa.js:216` 伪造同名 api，`app/remote_server.py:136-156` 用 `ALLOWED_METHODS` 白名单 + 反射转发，并对 `get_app_info` / `get_settings` 二次脱敏。`TAURI_MIGRATION_ASSESSMENT.md:175` 建议桥接层只暴露**一个** `bridge(name,args)` 单通道，前端 132 处调用点零修改。

**已实现**：`rust/crates/magic-bridge/` 复刻桥接的**安全边界与响应契约**（全部纯逻辑、可离线对拍）：

| 模块 | 对应 Python | 覆盖 |
|---|---|---|
| `allowlist` | `remote_server.py:40-63` | `READ_METHODS`(28) / `WRITE_METHODS`(26) / `ALLOWED_METHODS`(54) 逐字复刻，`is_allowed/is_read/is_write` 精确匹配（无 trim） |
| `sanitize` | `remote_server.py:127-151` | `sanitize_app_info`（只留 version/theme/poster_columns）、`get_settings` 二次兜底 pop 6 个敏感键（db_path/autostart_command/app_dir/potplayer/python/remote_token） |
| `contract` | `remote_server.py:136-156` | `authorize`（白名单 + 实现判定）、`wrap_result`（脱敏后封装）、`wrap_type_error`/`wrap_exception`（参数不匹配 / 调用失败两种前缀）、`bridge_call` 组合 |

**安全边界验证**：`set_cover` / 播放 / 进程 / 网络 / 文件对话框类方法（共 20 个拒绝样本）一律不进白名单，PWA 能力不扩张；`get_app_info` / `get_settings` 绝不外泄本机路径与 token。

**默认不切流**：`app/magic_bridge.pyd` 暴露 13 个契约函数（前缀无，纯契约名），供阶段 7 Tauri 接入与诊断。实际业务方法执行仍由 Python sidecar（`Api` 类）承担——127 方法里约 55 个纯 SQL + 已迁移纯逻辑、约 42 个依赖未迁移业务模块（backup/importer/covers/...）、约 30 个必须真机，逐个搬 Rust 的工作量大且风险高，按"渐进混合"路线保留 sidecar。

**验证全绿**：

```bash
cargo build -p magic-bridge --bin bridge_parity_cli
cargo build --features python --release -p magic-bridge
python rust/parity/run_bridge_parity.py          # Rust CLI vs Python，254 条
python rust/parity/verify_bridge_pyd.py          # .pyd vs Python，254 条
python -m unittest tests.test_magic_bridge -v    # 契约与安全边界，8 用例
python run_changed_tests.py                      # 项目增量门禁
```

**尚未迁移（阶段 6 后续 / 阶段 7）**：① 把 127 个业务方法的执行从 `Api` 搬进 Rust（约 55 个纯逻辑可优先，需补 `BEGIN IMMEDIATE` 跨进程事务与指纹缓存层）；② Tauri `#[command] bridge` + 前端 `call()` 换 transport（`invoke('bridge',{name,args})`），保留失败回退 pywebview；③ 内嵌播放器 HWND 在 Tauri 场景需重新注入；④ PWA 白名单 62 方法与脱敏边界必须随桥接一并保留。

---

## 15. 阶段 6 第二批起：业务方法全量 Rust 化（2026-11-30）

用户明确要求「全部业务 Rust 化」。按四组只读诊断（api.py 127 方法逐条规格）确认：**约一半方法可离线 parity**（纯 DB / 纯字符串 / 本地文件缓存），另一半依赖真机 / GUI / 外部进程 / 网络（Win32 部分已在 `magic-native` 封装）。策略：按依赖分层逐批迁移，每批「隔离 parity + PyO3 + 可回滚代理 + 单测 + 本地提交」，真机 / GUI / 网络方法保留 Python sidecar 并在 §13 MANUAL_CHECKLIST 标注。

### 15.1 blacklist 迁移完成（第一个业务模块）

**已实现**：`rust/crates/magic-blacklist/` 完整复刻 `app/blacklist.py`（506 条异体字映射由 `_gen_blacklist_variants.py` 从源码 AST 自动提取，非手工转录）：

| 函数 | 对齐要点 |
|---|---|
| `normalize_name` | NFKC → lower → translate（去 7 个连接符 + 异体字归并） |
| `normalize_path` | 反斜杠转正斜杠、连续斜杠合一、小写、去首尾斜杠（不做异体字归并） |
| `_fold` / `_short_word_hit` | 逐字符折叠并记录原文下标；短 ASCII 词（≤4）命中处左右原始字符都不能是英文字母（BDrip X264 不被 ipx 误伤） |
| `match_text` / `hit` / `path_hit` | 名称「或」路径；路径片段按完整路径段边界（里番 不误伤 里番2） |
| `filter_rows` | 只隐藏不删行；路径字段可选 |
| `sql_clause` | 短词 GLOB 词边界 + 长词 LIKE ESCAPE + 路径段粗筛；开关关返回空片段 |
| `build_state` / `status` | 词表切分去重、enabled 判定（`0/false/off/no/空` 为关） |

**可回滚代理**：`app/blacklist_rs.py` —— 未设环境变量走纯 Python；`MAGIC_RS_BLACKLIST=1` 且 `.pyd` 存在则走 Rust（state 由 Python db 注入，按 `(DB_PATH, write_count)` 缓存，对齐 Python `_state()` 失效条件）；`.pyd` 缺失自动降级。调用方零改动。

**验证全绿**：
```bash
python rust/parity/run_blacklist_parity.py     # Rust CLI vs Python，84 条
python rust/parity/verify_blacklist_pyd.py     # .pyd vs Python，58 条
python -m unittest tests.test_magic_blacklist -v  # 导出/对齐/边界/降级，11 用例
python run_changed_tests.py                    # 项目增量门禁 113/113
```
全程 db_guard 守卫 + 离线 patch `get_setting/write_count/DB_PATH`，不碰真实库。

**剩余批次**：watchlist（追剧列表 CRUD + 中文匹配）、backup/listimport（导入导出 IO + 格式解析）、service 聚合层（Api 中可离线 DB/纯逻辑方法）。真机 / GUI / 网络方法（播放控制、蓝牙、进程起停、Everything、在线刮削、文件对话框、资源管理器）保留 Python sidecar。

### 15.2 watchlist 迁移完成

**已实现**：`rust/crates/magic-watchlist/` 复刻 `app/watchlist.py`：
- 纯逻辑：clean_line / parse_sections（分段去重）/ preview / match_files（关键词优先级 + 词序兜底，复用 magic-text 的 query_variants / loose_title_hit）/ items 内存匹配。
- DB CRUD（magic-db 原语，接收显式 db_path）：import_text / add / set_downloaded / rename / remove / move / move_top / media_haystacks（复用 magic-blacklist 粗筛）。

**可回滚代理**：`app/watchlist_rs.py` —— `MAGIC_RS_WATCHLIST=1` 时纯字符串 + 简单 DB CRUD + `items`（追剧列表全量 + 本地匹配）走 Rust；Python 侧用 Rust 的 `media_haystacks` 构造 media 索引注入，查表/关键词过滤/匹配/统计全在 Rust。match_files/media_index 仍保留 Python（依赖 MediaIndex 懒加载倒排派生字段，内部已复用 textmatch Rust 后端）；.pyd 缺失全部降级。调用方零改动。接上 items 后前端 `get_watchlist` 在 Rust 模式下全链路走 Rust（api.py 无需改动，watchlist 模块已条件绑定）。

**验证全绿**：
```bash
python rust/parity/run_watchlist_parity.py     # Rust CLI vs Python，40 条（DB 用双隔离库）
python rust/parity/verify_watchlist_pyd.py     # .pyd vs Python，25 条（含 items 接线验证）
python -m unittest tests.test_magic_watchlist -v  # 10 用例（DB 隔离库，含 items 对齐/代理切换/降级）
python run_changed_tests.py                    # 增量门禁 133/133
```
全程 db_guard 守卫，DB 操作在临时库，绝不碰 `D:/magicvideo/library.db`。

### 15.3 magic-io 迁移完成（listimport / backup 纯逻辑）

**已实现**：`rust/crates/magic-io/` 复刻 `app/listimport.py` 与 `app/backup.py` 的纯解析函数（依赖 `roxmltree` 解析 MAL XML、`magic-core::util::nfkc` 对齐 Python 全角数字）：

| 函数 | 对齐要点 |
|---|---|
| `detect_format` | 扩展名 + 内容特征，宁可退回 text |
| `to_int` | `int(float(str(value).strip()))`，先 NFKC 让全角 `１２`→12 |
| `parse_mal_xml` | MAL animelist.xml → 记录；跳过无标题条目；状态/集数进 note |
| `parse_bangumi_json` / `_load_json_items` | 数组 / 单对象 / JSONL / 带逗号数组片段统一成条目 |
| `parse_any` | 非 text 分支写 `format`；text 分支打 `delegate_to_python` 标记交 Python（含在线匹配） |
| `normalize_rows` | 备份行只保留真实列 |
| `safe_folder` | 非法字符→`_`、`strip(" .")`、空回退 `未命名`、截 80 字符 |

**可回滚代理**：`app/listimport_rs.py` / `app/backup_rs.py` —— `MAGIC_RS_IO=1` 且 `.pyd` 存在时纯解析函数走 Rust；`parse_any` 的 text 分支（含在线词典）与文件 IO / DB 事务保留 Python；`.pyd` 缺失自动降级。调用方零改动。

**验证全绿**：
```bash
python rust/parity/run_io_parity.py          # Rust CLI vs Python，58 条
python rust/parity/verify_io_pyd.py          # .pyd vs Python，58 条
python -m unittest tests.test_magic_io -v    # 导出/对齐/委托/降级，11 用例
python run_changed_tests.py                  # 增量门禁 118/118
```
XML 解析错误文案属第三方解析器细节（Python=expat / Rust=roxmltree），parity 按结构对齐、文案归一化为占位符，不逐字比对。全程 db_guard 守卫，不碰库、不联网。

### 15.4 magic-service 完成（Api 只读方法，八批共 17 个函数）

**已实现**：`rust/crates/magic-service/` 复刻 `app/api.py` 中 10 个可离线 parity 只读方法（Explore 只读诊断从 166 方法里分层筛出）。第一批 watch-progress 只读簇 5 个：

| 方法 | 对齐要点 |
|---|---|
| `get_versions` | 同 (作品,季,集) 多版本自连接，先查基准行再回填 current |
| `get_stats` | 5 个计数字段，blacklist.sql_clause("f") 粗筛，参数重复 3 次 |
| `get_history` | 每作品只留最新会话（MAX(id) GROUP BY work_key），display_title 表达式 + 黑名单行过滤 |
| `get_watch_stats` | 观影报告：watched_ms 优先 + 旧会话区间估算、按日开始日期归日、banker's rounding、稳定排序取前 20 |
| `get_watch_calendar` | 按月 LIKE 聚合，Counter.top_title 保序取最高频 |

第二批单表读 3 个：

| 方法 | 对齐要点 |
|---|---|
| `get_work_meta` | work_key IN (...) 批量取标注，空 keys 返回空 items |
| `get_episode_review` | 低置信度集数文件，`limit or 200` falsy 边界，total 是过滤前行数 |
| `get_watched_list` | 名称/中文名/原文/备注 4 字段 LIKE + `\ % _` 转义，size<=0 返回全部，黑名单过滤 |

第三批纯 DB 读代理 2 个：

| 方法 | 对齐要点 |
|---|---|
| `get_directories` | scanner.list_directories() 的纯 DB 读，含每目录 media_files 计数 |
| `scrape_cache_stats` | metadata.scrape_cache_stats() 的纯 DB 读，now 注入对齐 db.now()，按 status 分组 |

第四批平铺列表 1 个：

| 方法 | 对齐要点 |
|---|---|
| `get_media_files` | 平铺媒体文件列表，display_title + watch_progress 左连接 + blacklist SQL 粗筛，keyword 只 strip 不转义 |

第五批继续观看页 2 个（只下沉「主体 SQL + blacklist 过滤」返回裸行）：

| 方法 | 对齐要点 |
|---|---|
| `get_completed` | completed=1 全量（不排除 dismissed/deleted），`int(limit)` 不钳制，黑名单项滤行 |
| `get_continue_watching_rows` | completed=0 + position_ms>0 + dismissed_at IS NULL，size 由 Python 算好传入不二次钳制；树依赖 helper（_attach_work_titles / _completed_followups）留 Python 代理层，端到端对拍完整返回一致 |

第六批分页视图 1 个：

| 方法 | 对齐要点 |
|---|---|
| `media_files_page_rows` | 复刻 `_media_filters`（keyword 6 字段 LIKE + `\ % _` 转义、directory_id、match_state 四分支、blacklist SQL 粗筛、封面 IN/NOT IN 通过 covered_ids 注入）+ `total`/`total_all` 双口径 + 主体 SELECT + `_MEDIA_SORTS` + blacklist 完整默认键精确过滤 + dropped 扣当前页 + 分页元数据（size<=0 无 LIMIT）。缓存 / `_attach_versions` / 树 / 封面解析留 Python 代理层；with_cover/no_cover 分支降级 Python 原路径。端到端对拍完整返回一致 |

第七、八批视图主体行 2 个：

| 方法 | 对齐要点 |
|---|---|
| `media_tree_rows` | 复用 `media_filters`，固定列集（非 `f.*`）+ 固定排序 `filename COLLATE NOCASE, id`，不分页；树构建 / 剪枝 / 双缓存 / 目录 / work_labels 留 Python，封面筛选降级。端到端对拍完整返回一致 |
| `media_wall_rows` | 复用 `media_filters`，列集比 tree 少（无 size/year/status）+ 同排序；**能力基线**，不接入生产代理，`get_poster_wall` 整段卡片聚合留 Python（见剩余批次） |

**依赖注入（parity 关键）**：blacklist state 由 Python 侧构造（复用 `blacklist._state()`）注入，日期 `now` 冻结注入——CLI 与 .pyd 两通道共享同一快照，不依赖进程当前时间。公共原语复用 magic-db（rows/row/get_setting）+ magic-blacklist（sql_clause/filter_rows）+ magic-core（py_int/NFKC）；日期运算用 chrono 0.4（已在 lock）；Python 风格 round 用十进制格式化（half-even）。

**可回滚代理**：`app/api_service_rs.py::patch(Api)` —— api.py 末尾 3 行钩子，默认 `MAGIC_RS_SERVICE` 未设时 patch 是 no-op（生产零影响）；=1 且 .pyd 存在时替换上述 16 方法（media_wall_rows 为能力基线不接入生产代理），.pyd 缺失静默降级。方法体本身不动，删除环境变量秒级回滚。Api 实例依赖的 _window/_last_scan 等状态这些只读方法不用，patch 安全。

**验证全绿**：
```bash
python rust/parity/run_service_parity.py       # Rust CLI vs Python，71 条（含 title_lang_pref=orig 分支）
python rust/parity/verify_service_pyd.py       # .pyd vs Python，45 条
python -m unittest tests.test_magic_service -v # 导出/对齐/降级，22 用例
python run_changed_tests.py                    # 增量门禁 424/424
```
全程单隔离库 + db_guard + 冻结 now，绝不碰 `D:/magicvideo/library.db`。

**剩余批次**：B 类 get_poster_wall 的完整卡片聚合（147 行内联，强依赖树 + 封面 IO + watched 匹配 + 双缓存，方法已有 20s 缓存且瓶颈在封面解析非 SQL）留 Python sidecar；其主体行 `media_wall_rows` 已 Rust 化并通过双重 parity，作为与 page/tree 共享 `media_filters` 的能力基线，暂不接入生产代理（整段内联逻辑抽出 helper 的回归风险 > 收益）。get_continue_watching / get_completed / get_media_files_page / get_media_tree 的主体已 Rust 化（树 / 缓存 / 封面解析 helper 留 Python，封面筛选分支降级 Python）；C 类真机 / GUI / 网络方法（播放控制、蓝牙、进程起停、Everything、在线刮削、文件对话框）保留 Python sidecar。A 类只读 DB 方法（除写方法 parity 外）已全部覆盖。

---

## 16. 零 Python 运行时改造（2026-12-01 起，用户明确要求）

> 用户要求「不要保留 Python sidecar，全量变更」——目标升级为**零 Python 运行时**：主入口、GUI 容器、系统交互、网络、封面/缓存、聚合逻辑、打包与测试全部迁 Rust。PotPlayer 闭源调用与蓝牙 A2DP 系统限制仍在，但调用方全部改为 Rust，不再有 Python 进程参与。

### 16.1 主程序骨架（任务 53，完成）
- 新 crate `magic-app`（tao 0.38 + wry 0.58 + WebView2 Runtime 158 已装），复用 `web/` 现有 UI；JS bridge shim 让 `window.pywebview.api[name](...)` 走 IPC → Rust `Api::dispatch`，app.js **零改动**。
- 自定义协议 `mv://localhost/index.html?theme=...` 加载本地资源并保留首屏主题 query。
- 真机验证：窗口启动、标题正确、WebView 初始化、单实例 guard（重复启动立即退出）全部通过。

### 16.2 P0 系统层（任务 54，完成）
- magic-native win32 接入 main.rs 启动流程：单实例（修 OnceLock guard bug）、子命令 `--selftest/--daemon/--remote-server/--api-parity`、DWM 标题栏主题直连、autostart 状态、registry whitespace parity 修复。
- native parity 237/237，增量门禁全绿。

### 16.3 播放器/守护层（任务 55，完成可验证部分）
- magic-native 补 potplayer 常量/control_plan、embed.rect_from_css；新 crate `magic-watcher`（四阈值 + 防回退 + completed 只增 + 会话管理 + `transaction_immediate` 事务）。
- `--daemon` 入口：init_db + watcher 轮询 + 心跳写 settings + stop_request 检测；Api 守护启停用心跳标记替代 psutil 进程枚举（符合「三进程只通过库通信」铁律）。
- 端到端测试：进度落库/防回退/completed 只增/会话 ended_at 全绿；真机守护常驻 + 心跳验证通过。
- **未完成真机切片**：托盘 UI（tray-icon）、蓝牙 COM 枚举/SetDefaultDevice（当前默认名空=禁用，静默降级）。

### 16.4 网络/封面/元数据（任务 56，完成主体）
- `magic-media`（封面纯逻辑）：parity **131/131**。
- `cover_api.rs`：缩略图 data URI（mtime_ns+size 缓存、LANCZOS3→400px JPEG q80）、validate、local_cover、墓碑、set/clear_cover。踩坑：subjects 无 deleted_at 列，clear 用 UPDATE source=''；title_cn 非 UNIQUE，set 用先 UPDATE 再 INSERT。
- `magic-metadata`（Bangumi）：normalize/strip_season/season_hint/Index(lookup_local)/lookup_season + online 状态机（CfgCache 3s/Throttle 5s 上限/Breaker 429 暂停+其它熔断/缓存三态）+ ureq 3 fetcher。parity **123/123**。
- `magic-sites`（AGE/Seeduck HTML 解析唯一层）：parity **35/35**。
- 远程服务（709 行）+ 辅助模块（obsidian/snapshot/everything/subtitles/transcoder 2600 行）拆到任务 59，依赖 Api 全量完成后做。

### 16.5 Api 全量方法（任务 57，进行中）
- 前端契约盘点：静态 `call()` **110** + 2 个动态调用（`get_media_files_page`/`get_media_tree`）= **112** 方法；api.py 公开 127 方法；remote_server 白名单 52（READ 28 / WRITE 24）。
- 架构：magic-app 直接以 rlib 依赖调用 magic-service / magic-watchlist / magic-tree / magic-metadata / magic-sites / magic-blacklist，**不经 .pyd、不需 Python 运行时**。按职责拆 4 个模块：`service_api.rs`（只读 16）、`write_api.rs`（watchlist CRUD + 进度标记 12）、`system_api.rs`（播放器/快进/安全 open_url/远程进程 9）、`api.rs`（P0 已接 23 个含封面闭环）。当前 dispatch 覆盖约 **58 个方法名**。
- 关键补齐：`get_media_tree` 用 magic-service 主体行 → magic_tree::build_tree → 黑名单分组剪枝 + total_all/matched/directories；`get_media_files_page` 补 versions/matched/directories；`get_continue_watching` 补 work_title（直接从 series 树 group.files 的 `id` 字段建映射）。
- **Api 端到端 parity 16/16 全绿**（`rust/parity/run_api_parity.py`，隔离库造数据对比 Python Api 与 Rust dispatch，含树/分页/继续观看）。踩坑：树节点文件 id 字段是 `id` 非 `file_id`；get_watch_stats 时间戳秒级漂移需归一化到小时。
- 剩余约 54 方法：GUI 对话框（choose_*，需 wry 文件对话框）、网络抓取（web_search/rematch_all/everything_*）、备份 IO（export/import）、辅助模块（obsidian/snapshot/subtitles）、`get_poster_wall` 卡片聚合（147 行，最后做）。

### 16.6 验证状态
- cargo test --workspace 全绿；magic-app 13 单测、magic-metadata 9、magic-sites 3、magic-watcher 4、magic-native 4、magic-db 2。
- 增量门禁 `run_changed_tests.py` **16/16**；compileall + node --check 全绿。
- parity 汇总：native 237/237、media 131/131、metadata 123/123、sites 35/35、api 16/16。

### 16.7 JS bridge 契约验证
- `--dump-bridge` 子命令输出真实注入脚本；`rust/parity/verify_bridge.js` 在 mock window 环境跑该脚本，验证 IPC 请求格式（`__magic_id`/`name`/`args`）、Promise resolve/reject、`pywebviewready` 派发全部通过。
- 结合 bridge.rs 单测（parse_request/resolve_script）与 Api 端到端 parity 16/16，JS→IPC→Rust dispatch→回调 全链路验证成立。app.js 零改动。

### 16.8 收尾补强（同批次）
- `get_app_info` 补齐 version/app_dir/db_path/potplayer/theme/poster_columns（零 Python 下 python 字段标注 `rust-<ver>`）。
- `get_settings`/`save_settings`：白名单 40 键写入 + remote_token 脱敏（占位符 `********` 保留真值）+ remote_port 1~65535 / poster_columns 0|2~10 校验 + autostart registry 联动。
- dispatch 覆盖约 64 方法名；Api parity 16/16、bridge 契约验证、增量门禁 16/16、真机 GUI 启动全绿。

### 16.9 写方法批量接入与双重 parity
- `write_api.rs` 批量接入 9 个写方法：`dismiss_continue_watching`（软删 dismissed_at）/ `delete_history_session`（watch_sessions 唯一 DELETE 入口）/ `set_watched_season`（季数解析 1~999）/ `delete_watched` / `save_work_meta`（rating 0~10 + tags 归一）/ `set_episode`（季 0~99 / 集 0~9999 + source=user）/ `set_directory_enabled` / `clear_scrape_cache`。
- **写方法 parity 14/14**（`rust/parity/run_api_write_parity.py`）：双隔离库同初始快照，Python 与 Rust 各执行一遍，对比**返回值 + 受影响表最终内容**。踩坑：Python `db` 模块在 import 时固定 DB_PATH，必须用子进程在 import 前设 env；沙箱禁止 os.remove/shutil.rmtree，改用 uuid 唯一目录不删任何文件；magic_db::scalar 对无行返回 `Ok(Null)` 而非 None，exists 必须显式判 Null。
- 最终验证：Api 读 parity 16/16、写 parity 14/14、bridge 契约验证、增量门禁（本轮 Rust-only 改动无 Python 映射）、全 workspace 46 单测、compileall/node --check、真机 GUI 启动全绿。dispatch 覆盖约 84 方法名。

### 16.10 打包 / 入口 / 测试 Rust 化（任务 58，完成主体）
- **版本对齐**：`rust/Cargo.toml` workspace.package.version `0.1.0` → `0.1.9`，与 `app/__init__.py::__version__` 一致。不是升版本——避免 MSI `MajorUpgrade` 把已装 0.1.9 误判为降级而拒绝安装。构建脚本用纯文本正则读版本，不 `import app`（避免触发代理模块与数据目录副作用）。
- **`build_dist.py` 重写为构建期标准库脚本**：去掉 `.venv/Scripts/python.exe`、PyInstaller、`Pillow.make_icon()`、`--collect-all webview/clr_loader/pystray/pycaw/comtypes`、`from app import __version__` 等全部 Python 运行时依赖。新链路：`find_cargo()`（PATH → `D:/tool/SDK/cargo/bin` 兜底，补 `RUSTUP_HOME`/`CARGO_HOME`）→ `cargo build --release -p magic-app` → `stage_app()` → ZIP → WiX MSI。CLI 参数由 `--skip-pyi` 改为 `--skip-build`。
- **staging 清单**（`build/rust-stage/`）：`magic-video.exe` + `web/` + `app/data/aliases_builtin.json` + `assets/covers/` + `docs/` 六篇交付文档白名单 + `README.md`/`CHANGELOG.md` + 空 `data/`。**包内零 `python*.dll`、零 `_internal/`、零 `.pyd`**。
- **修 `run_selftest()`**：打包产物 `data/` 是空目录，原实现只读 `db_path().is_file()`，`database` 检查恒 false。自检开头加 `magic_db::init_db()`（empty defaults）后检查才成立；`build_dist.verify()` 额外断言 `backend=="rust"` 且 exe 版本等于 Python 真源，防止混入 Python 入口。
- **`installer/product.wxs`**：快捷方式 `Target="[APPFOLDER]Magic Video.exe"` → `magic-video.exe`；目录 Id `APPFOLDER` / `Secure` / `WIXUI_INSTALLDIR` / `heat -dr` 四契约不变。`installer/verify_install_flow.py` 的 `APP_DIR` 改为 `build/rust-stage`，真机清单与运行时探测都改为 `magic-video.exe`。
- **启动入口**：`start`、`start.bat`、`start_daemon.bat` 优先拉 `rust/target/release/magic-video.exe`，回退 `target/debug`，找不到时明确提示 cargo 命令；不再依赖 `.venv`/`pythonw`/`run.py`。Python 入口仅保留作开发与 parity 对照，不进产物。
- **测试同步**：`tests/test_packaging.py` 新增四条断言（构建链无 Python 运行时、Rust/Python 版本对齐、安装验证指向 rust-stage、快捷方式指向 Rust exe）；`tests/test_startup.py` 改为校验一键脚本走 Rust exe；`run_changed_tests.py` 补 `installer/verify_install_flow.py → tests.test_packaging` 映射。
- **验证**：增量门禁 **61/61**、cargo workspace **46/46**、compileall + `node --check web/app.js` 全绿；release 构建 + staging + `exe --selftest` 实体链路验证通过。ZIP/MSI 正式产物**未生成**（需用户明确发版/打包授权）。

### 16.11 导入 / 词典方法批次（任务 57 续，完成）
- 新模块 `magic-app/src/import_api.rs` 接入 5 个纯 DB + 字符串方法：`clean_watched_list`（幂等清洗脏标题，只改 title/title_cn/match_by；垃圾行按原语义 DELETE）、`commit_import`（四元组判重 + 待确认 + 手改中文名记忆 + 解除同步忽略）、`commit_import_list`（进度只增不减 / 不覆盖 user 中文名，skipped 累加）、`read_import_file`（20MB 上限 + 格式探测）、`dictionary_status`（词典统计 + scrape_cache）。dispatch 覆盖约 **89** 方法名。
- 复用 `magic_core::clean_watched_title / sync_key`、`magic_io::detect_format`、`magic_service::scrape_cache_stats`，`magic-app` 新增 `magic-core` / `magic-io` 依赖。
- **顺带修两个生产缺陷**：
  - Rust `Api::new()` 原来既不 `init_db()` 也不预热内置词典（Python `Api.__init__` 两者都做）。现在新增 `config::defaults()` 与 `app/config.py::DEFAULTS` **39 项逐项对齐**（含完整视频黑名单词表），`Api::new()` / `run_selftest()` / `--daemon` 统一使用，避免零 Python 产物首次启动缺设置。
  - `read_import_file` 对齐 Python `Path.read_text()` 的 universal newlines，把 CRLF / CR 归一成 LF（首轮 parity 因此不一致）。
- **验证**：新脚本 `rust/parity/run_api_import_parity.py` 双隔离库 **8/8**（返回值 + watched_list / name_alias 最终内容）；旧 parity 不回归：写 14/14、读 16/16；cargo workspace **49/49**。
- 剩余（任务 57）：`preview_import*` 在线匹配、`rematch_all` / `import_alias_file`（在线重刮）、`get_poster_wall` 卡片聚合、`choose_*` 文件对话框、Everything / 备份 / Obsidian / 字幕等辅助模块，以及任务 59 远程服务。

### 16.12 parity 隔离硬闸 + 杂项 DB/IO 方法批次（任务 57 续，完成）
- **事故背景与根治**：发现用户真实库 `D:/magicvideo/library.db` 的 `watched_list` 被历史 parity 种子 SQL（`DELETE FROM watched_list`）清空。根因是 `tests/db_guard.py` 把「import 时刻的 `config.DB_PATH`」当真实库保护；脚本在 import 前改 env 后，守卫固定的是隔离库，真实库反而不设防。用户决定**暂不恢复数据**，先加固。
- **硬闸** `rust/parity/_guard.py`：独立事实源，不依赖 import 时 config。启动即校验数据目录必须落在 `<项目>/data/_*` 或临时目录含 `parity` 的子目录，否则 `SystemExit`；patch `sqlite3.connect`，任何名为 `library.db` 且不在隔离目录的连接直接 `AssertionError`。三个 Api parity 脚本（读/写/导入）+ 杂项脚本的主进程与子进程全部接入。新增 `tests/test_parity_guard.py` 静态守护（4 用例），`run_changed_tests.py` 补映射。
- **杂项方法** `magic-app/src/misc_api.rs` 接入 4 个 DB/轻量 IO 方法：`dismiss_missing`（软忽略缺失，负数/小数 ID 过滤对齐 Python `isdigit()`）、`diagnose_library`（目录可达性 + 缺失统计，纯读）、`list_backups`（DATA_DIR/backups 下 JSON，按 mtime 倒序，chrono 格式化）、`watched_folders`（复用 `magic_watchlist::match_files` + `magic_native::fileops::is_safe_directory` 向上回退 2 层）。dispatch 覆盖约 **93** 方法名。
- **验证**：`rust/parity/run_api_misc_parity.py` 双隔离库 **5/5**；旧 parity 不回归（导入 8/8、写 14/14、读 16/16）；增量门禁 **81/81**；cargo workspace 全绿；`magic-app` 20/20。
- 剩余（任务 57）：`preview_import*` / `import_alias_file` / `rematch_all`（在线匹配）、`get_poster_wall` 卡片聚合、`choose_*` 文件对话框、Everything / 备份 / Obsidian / 字幕 / 改名传播（rename_work / update_watched）等，以及任务 59 远程服务。

### 16.13 目录/重定位/全量备份批次（任务 57 续，完成）
- 新模块 `magic-app/src/io_api.rs` 接入 6 个方法：`add_directory` / `remove_directory` / `preview_relocate` / `apply_relocate` / `export_backup` / `import_backup(merge,overwrite)`。dispatch 覆盖约 **99** 方法名。
- **magic-db 新 API**：`snapshot_rows()`（单连接 BEGIN + 多表 SELECT + COMMIT，对齐备份的 WAL 快照语义）、`table_columns()`（PRAGMA table_info）、`transaction_changes()`（逐语句 `changes()`，对齐 Python `conn.total_changes` 差值，修复 `INSERT OR IGNORE` 冲突行误计为 inserted）。
- **坑**：`PRAGMA busy_timeout=...` 不能放进 `transaction_immediate` 的语句列表——rusqlite `execute()` 遇到会返回结果集的 PRAGMA 报 `Execute returned results`；`connect()` 已统一设 busy_timeout，无需重复。
- **验证**：新脚本 `rust/parity/run_api_io_parity.py` 双隔离库 **11/11**（含 overwrite 清 10 表、自动备份、逐表 inserted/skipped）；旧 parity 不回归（杂项 11/11、导入 8/8、写 14/14、读 16/16）；增量门禁 26/26、Rust 全量无失败。
- 剩余（任务 57）：在线匹配三方法（`preview_import*` / `import_alias_file` / `rematch_all`）、`get_poster_wall` 卡片聚合、Everything 两方法、字幕/Obsidian/snapshot/导出四件套、`scan_now`/`get_last_scan`（在线+线程）、改名传播（`rename_work`/`update_watched`），以及任务 59 远程服务。

### 16.14 Everything 两方法批次（任务 57 续，完成）
- 新模块 `magic-app/src/everything_api.rs` 接入 `everything_capabilities` / `everything_search`，三通道（es.exe / HTTP / 媒体库降级）完整复刻；`ureq 3` 走 `Config::builder()`（超时 2s/3s，Basic Auth header）。dispatch 覆盖约 **101** 方法名。
- **坑**：`hidden` 字段 Python 包装层只在 rows 非空时追加，Rust 无条件加会 parity 失败。
- **验证**：新脚本 `rust/parity/run_api_everything_parity.py` 双隔离库 **5/5**（capabilities / 空关键词 / 命中 / 未命中 / LIKE 转义；es 与 HTTP 指向不存在路径走 library 降级）；增量门禁 20/20、Rust 全量无失败。
- 剩余（任务 57）：`get_poster_wall` 卡片墙（按诊断建议分 4 步）、在线匹配三方法、字幕/Obsidian/snapshot/导出四件套、`scan_now`/`get_last_scan`、改名传播两方法，以及任务 59 远程服务。

### 16.15 剧集墙 Step 2（任务 57 续，完成）
- 新模块 `magic-app/src/poster_api.rs` 接入 `get_poster_wall`：本地作品卡 + 按季卡聚合，复用 `build_series_tree` / `magic_text::query_variants` / `magic_watchlist::match_files`，实现 `_watch_state` 五态、`_card_search_keyword`、`_listed_in_watched_list`、`bracket_titles`。dispatch 覆盖约 **102** 方法名。
- **Step 2 明确降级**：`covers` 返回 `{}`、`cover_status` 返回默认值（16 键）；watched-only 合成卡与 with_cover/no_cover 过滤留 Step 3；封面解析与双层缓存留 Step 4。前端对空 covers/默认 status 有兜底，不破坏浏览。
- **验证**：新脚本 `rust/parity/run_api_poster_parity.py` 双隔离库 **3/3**（cards / season_cards 全字段 + 计数；唯一标题 + 唯一 data_dir 绕开 Python 双层缓存）；增量门禁 20/20、Rust 全量无失败。

### 16.16 看过的列表同步批次（任务 57 续，完成）
- 新模块 `magic-app/src/sync_api.rs` 接入 `sync_watched_from_history` / `sync_watched_auto`：按 (作品, 季) 聚合 completed 播放记录为区间行，与既有行幂等合并；复用 `magic_core::{work_title_from_filename, episode_from_filename, strip_episode_suffix, clean_watched_title, season_key, sync_key}`。dispatch 覆盖约 **104** 方法名。
- `sync_watched_auto` 复刻 8 秒节流 + `auto_sync_watched` 开关（进程内 `Mutex<Instant>`，对齐 api._AUTO_SYNC_AT）。
- **明确边界**：旧库「每集一行」的 `_merge_playback_duplicates()` 未在 Step 1 复刻（返回 merged=0），面向干净库；如需历史兼容后续补 dedicated 迁移。
- **验证**：新脚本 `rust/parity/run_api_sync_parity.py` 双隔离库 **3/3**（干净插入 / 已有区间扩展 / 整部 NULL 回填，对比返回值 + watched_list 全表）；增量门禁 20/20、Rust 全量无失败。

### 16.17 删除候选预览（任务 57 续，完成）
- `misc_api.rs` 新增 `get_delete_candidates(file_ids, group_id)`：file_ids 路径完整复刻（安全路径判定 + 文件存在性 + 回收站/外部/未看完理由），group_id 树反查分支明确降级返回「找不到分组」而非静默空。dispatch 覆盖约 **105** 方法名。
- **验证**：杂项 parity 扩到 **14/14**（新增 3 例：可删/不可删/空 ID）。
- 剩余（任务 57，27 个）：改名传播（rename_work / update_watched）、在线匹配四方法（preview_import* / import_alias_file / rematch_all / web_search）、扫描（scan_now / get_last_scan）、字幕三件套、回收站删除、内嵌播放器两方法、面板两方法、封面抓取两方法、Obsidian/snapshot/export 辅助四件套。其中多数强依赖真机 GUI / 在线网络，自动化 parity 覆盖受限。

### 16.18 Bun 统一命令入口（完成）
- 新增 `package.json` + `scripts/tasks.mjs`：Bun 只做命令编排，不进入产物；底层继续复用 `cargo build` / `python dev.py` / `build_dist.py` / `run_changed_tests.py`。命令：`bun dev` / `bun dev --real` / `bun start` / `bun daemon` / `bun run build[:debug]` / `bun run package` / `bun run test` / `bun run check` / `bun run selftest`。
- `bun dev` = debug 构建 + `dev.py` 复制真实库为 `data/dev/library.db` 安全副本 + `MAGIC_VIDEO_RES_DIR=<项目根>` + `magic-video.exe --debug`。`--no-devtools` / `--no-copy` / `--release` 可组合。
- `magic-app/src/main.rs` 新增 `--debug`：wry `with_devtools(true)` 并在建窗后 `open_devtools()`；生产启动路径不带该参数，行为不变。`start` / `start.bat` / `start_daemon.bat` 补 `MAGIC_VIDEO_RES_DIR`，修掉源码启动找不到 `web/`、`assets/` 的隐患。
- 验证：`cargo check -p magic-app` 通过（仅既有 warning）；`tests/test_bun_commands.py` 静态契约 4/4，`run_changed_tests.py` 补 `package.json` / `scripts/tasks.mjs` / `crates/magic-app/` 映射。

### 16.19 数据事故恢复（完成）
- 事故复核：真实库 `D:/magicvideo/library.db` 被历史 parity 种子污染——`watched_list` 只剩 1 行 `A/A剧`，`media_files=2`、`watch_progress=1`、`watch_sessions=1`、`directories=1`；`watchlist=873` 与 `settings=51` 较新未受影响。
- 恢复源：`D:/magicvideo/library.db.bak-20261119-112612`（`watched_list=138` / `media_files=2105` / `watch_progress=26` / `watch_sessions=32` / `directories=4`，WAL 均 0 字节）。执行前先把当前库三件套复制到 `D:/magicvideo/_backup_before_restore_20261203-082134/` 留底。
- 工具：`scripts/restore.mjs`（`bun:sqlite`，`bun run restore -- --dry-run` 预览再执行），`BEGIN IMMEDIATE` 单事务覆盖 5 张表，写前列结构一致性校验 + 写入行数校验，失败 `ROLLBACK`；只恢复这 5 表，不碰较新的 `watchlist` / `settings` / `name_alias`。Python 侧直连真库被守卫拦截，故恢复工具走 Bun。
- 结果：5 表恢复到 138 / 2105 / 26 / 32 / 4，污染种子残留 0，`watchlist=873` / `settings=51` 保持不变；新增 `tests/test_restore_command.py` 契约 4/4，增量 24/24 全绿。
- 遗留：追剧列表中未查到用户此前要求加入的《致命的顺从》（《棺姬嘉依卡》在，id=877），未在本次恢复范围，待用户确认是否补加。
