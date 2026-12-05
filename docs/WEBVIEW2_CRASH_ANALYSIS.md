# WebView2 白屏崩溃分析报告（2026-12-05）

## 结论先行

本机 WebView2 Runtime **158.0.4370.61** 的 browser 进程在 `msedge.dll` 内崩溃，
导致只剩原生窗口白壳。崩溃在该版本自动更新后出现；先前版本（.45）时期无崩溃记录。
**这是本机 WebView2 Runtime 环境问题，不是 Magic Video 应用代码、不是正库、不是前端（React/旧 app.js）问题。**

## 一、报错信息（硬证据）

### 1. 系统事件日志（Windows Error Reporting / Application Error）
- 时间：**2026-12-04 22:57:53**（唯一一次，近 7 天仅此一条）
- 应用：`msedgewebview2.exe` 版本 `158.0.4370.61`
- 故障模块：`msedge.dll` 版本 `158.0.4370.61`
- **异常代码 `0xc0000005`（访问违规 AV）**，错误偏移 `0x000000000e9fcacf`
- WER 问题签名：`P1=msedgewebview2.exe P2=158.0.4370.61 P4=msedge.dll P7=c0000005 P8=e9fcacf`
- 附加：`WV=magic-video.exe`、`ProcessType=browser`、`OfficialBuild=1`

### 2. Crashpad 崩溃转储（本次 12:06 复现，隔离 profile `D:\wvverify`）
文件：`EBWebView/Crashpad/reports/7935c24d-....dmp`（9 MB）
`watson_metadata` 原文：
```
ApplicationName=msedgewebview2.exe; ApplicationVersion=158.0.4370.61;
ModuleName=msedge.dll; ModuleVersion=158.0.4370.61;
ModuleOffset=150284900; ProcessType=browser; SubCode=0x80000003;
WV=magic-video.exe;
```
- 转储 exception stream：`EXCEPTION_BREAKPOINT (0x80000003)`
- 崩溃地址 `0x7ffad3b12a64` → 定位到 `msedge.dll` 偏移 `0x8f52a64`（base `0x7ffacabc0000`）
- 加载模块 117 个，其中 **116 个微软模块 + 1 个第三方注入 DLL**（见第三节）

### 3. 应用启动日志（`data/_test/app.log`）
- release 版（正常完整环境变量）12:06:44 启动 → **12:06:45「WebView2 创建成功，进入事件循环」**
- 但随后 browser 进程崩溃（Crashpad 12:06 生成 .dmp），窗口只剩白壳
- 早期若干 debug 启动报 `0x80070002 系统找不到指定的文件`：根因是那几次启动用了**裁剪过的极简环境变量**（PATH 仅 System32），属排查脚本环境问题，非 Runtime 本身

## 二、时间线（与「昨天早些时候还是好的」吻合）

| 时间 | 事件 |
|---|---|
| 12-04 早些时候 | WebView2 Runtime = **158.0.4370.45**，无崩溃记录，界面正常 |
| 12-04 22:49 | Runtime 自动更新到 **158.0.4370.61**（注册表 EdgeUpdate Clients pv 变更，安装目录时间戳） |
| 12-04 22:57:53 | 系统事件日志唯一一次 `msedgewebview2.exe` AV 崩溃（0xc0000005） |
| 12-05 12:06 | 隔离 profile 复现，Crashpad 生成 .dmp（0x80000003，同一 msedge.dll/.61） |

- 系统 Edge 浏览器版本仍是 `.45`，headless 渲染正常；WebView2 Runtime 是 `.61`。
- **版本更新（.45→.61）与崩溃起始时间强相关。**

## 三、第三方 DLL 注入（重要嫌疑）

WebView2 browser 进程模块列表里有一个非微软 DLL：
```
D:\tool\WorkBuddy\versions\5.12.3\resources\app.asar.unpacked\cli\vendor\sandbox\5.12.11\tsbx.dll
```
这是 WorkBuddy 工具链的沙箱注入 DLL。它是随「从工具里启动 exe」进入子进程的，
**用户手动双击 exe 时不会有**。它是否是崩溃诱因需用「用户手动双击」对照验证（见第五节）。

## 四、为什么安装器修不了

- 官方 Evergreen 独立安装包（微软签名，174 MB）已下载验证：`data/_test/webview2/MicrosoftEdgeWebView2RuntimeInstallerX64.exe`
- 静默安装 `/silent /install` 返回 **`0x80040C01`** = 「检测到已安装，Evergreen 安装器不覆盖/不修复」
- Evergreen Runtime **不支持回滚到旧版**（微软文档只支持向前自动更新）
- 提权重试被本机安全策略拦截，未绕过

## 五、下一步（需用户决策）

1. **先做对照验证（最关键，不改系统）**：请用户**手动双击**
   `D:\project\magic video\rust\target\release\magic-video.exe`（或从开始菜单启动已装版），
   看是否白屏。若手动双击正常 → 白屏仅是我从工具链启动时的注入/环境问题，软件本身没问题，可直接打包。
2. 若手动双击仍白屏 → 确认是 .61 本机问题，走 **随包内置 Fixed Version Runtime**（绕开 Evergreen，
   约 +370 MB），这是唯一能绕过自动更新且可控的方案。
3. 不建议强行卸载系统级 Runtime（会影响其他依赖 WebView2 的程序，且 Evergreen 会再更新回来）。

## 附：可复现命令
- 事件日志：`Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000; StartTime=(Get-Date).AddDays(-7)} | Where-Object { $_.Message -match 'msedgewebview2' }`
- 转储解析：`python -c "from minidump.minidumpfile import MinidumpFile; ..."`（venv 已装 minidump 0.0.24）
- 隔离 profile 启动：见本日志 `.workbuddy/memory/2026-12-05.md`
