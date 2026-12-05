// Magic Video 开发命令统一入口：bun dev / bun run package / bun start ...
// 生产产物仍然是零 Python 运行时的 Rust exe；这里只负责构建、启动与门禁编排。
import { existsSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST = path.join(ROOT, "rust", "Cargo.toml");
const EXE_DEBUG = path.join(ROOT, "rust", "target", "debug", "magic-video.exe");
const EXE_RELEASE = path.join(ROOT, "rust", "target", "release", "magic-video.exe");
const REAL_DATA = "D:\\magicvideo";

function envOf(extra = {}) {
  const env = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value !== undefined) env[key] = value;
  }
  return { ...env, ...extra };
}

function fail(message) {
  console.error(`[bun] ${message}`);
  process.exit(1);
}

function findCargo() {
  if (process.env.MV_CARGO) return process.env.MV_CARGO;
  const local = "D:/tool/SDK/cargo/bin/cargo.exe";
  if (existsSync(local)) return local;
  const home = process.env.USERPROFILE || process.env.HOME || "";
  const userCargo = path.join(home, ".cargo", "bin", "cargo.exe");
  if (existsSync(userCargo)) return userCargo;
  return "cargo";
}

function findPython() {
  if (process.env.MV_PYTHON) return process.env.MV_PYTHON;
  const venv = path.join(ROOT, ".venv", "Scripts", "python.exe");
  if (existsSync(venv)) return venv;
  return "python";
}

function cargoEnv() {
  const extra = {};
  const rustup = "D:/tool/SDK/rustup";
  const cargoHome = "D:/tool/SDK/cargo";
  if (!process.env.RUSTUP_HOME && existsSync(rustup)) extra.RUSTUP_HOME = rustup;
  if (!process.env.CARGO_HOME && existsSync(cargoHome)) extra.CARGO_HOME = cargoHome;
  return envOf(extra);
}

async function run(cmd, args, options = {}) {
  const visible = [cmd, ...args]
    .map((item) => (/\s/.test(item) ? JSON.stringify(item) : item))
    .join(" ");
  console.log(`[bun] $ ${visible}`);
  const proc = Bun.spawn({
    cmd: [cmd, ...args],
    cwd: ROOT,
    env: options.env ?? envOf(),
    stdio: ["inherit", "inherit", "inherit"],
  });
  const code = await proc.exited;
  if (code !== 0) throw new Error(`命令失败（退出码 ${code}）：${visible}`);
}

function splitFlags(argv) {
  const flags = new Set();
  const forward = [];
  for (const item of argv) {
    if (item === "--") continue;
    if (item.startsWith("--")) flags.add(item);
    else forward.push(item);
  }
  return { flags, forward };
}

async function build(profile) {
  const release = profile === "release";
  await run(findCargo(), [
    "build",
    ...(release ? ["--release"] : []),
    "-p", "magic-app",
    "--manifest-path", MANIFEST,
  ], { env: cargoEnv() });
  const exe = release ? EXE_RELEASE : EXE_DEBUG;
  if (!existsSync(exe)) fail(`cargo 未生成 ${exe}`);
  return exe;
}

async function dev(argv) {
  const { flags, forward } = splitFlags(argv);
  const exe = await build(flags.has("--release") ? "release" : "debug");
  const useReal = flags.has("--real");
  const dataDir = useReal ? REAL_DATA : path.join(ROOT, "data", "dev");
  // 纯 Rust + React：dev 用 data/dev 隔离空库（Rust 会自动 init_db），不复制真实库。
  // 数据/资源目录用命令行参数传（main.rs --data-dir/--res-dir），explorer 启动无法传 env。
  const exeArgs = ["--data-dir", dataDir, "--res-dir", ROOT, ...forward];
  if (!flags.has("--no-devtools")) exeArgs.push("--debug");
  console.log(`[bun] dev 数据目录：${dataDir}${useReal ? "（真实库，调试写入会进历史）" : "（隔离空库）"}`);

  if (process.platform !== "win32" || flags.has("--direct")) {
    // 非 Windows 或显式 --direct：保留阻塞式启动，环境变量传目录。
    await run(exe, exeArgs, {
      env: envOf({ MAGIC_VIDEO_DATA_DIR: dataDir, MAGIC_VIDEO_RES_DIR: ROOT }),
    });
    return;
  }

  // Windows 默认走 explorer.exe ShellExecute 启动一个临时 .cmd 包装：
  // 由工具链/终端直接 spawn 的进程会被注入 tsbx.dll 并裁剪 env，
  // WebView2 初始化卡住 → 主窗口纯白（截图实测）。explorer 启动脱离注入链，
  // 与用户手动双击行为一致，WebView2 正常渲染。
  // 用 .cmd 包装而非 explorer 直接带参：explorer 对 exe 的命令行参数转发不可靠
  // （实测带 --data-dir 时进程根本不启动），.cmd 里 set env + start 稳定生效。
  const quotedArgs = exeArgs.map((item) => (/\s/.test(item) ? `"${item}"` : item)).join(" ");
  const launcher = path.join(ROOT, "data", "_dev_launch.cmd");
  writeFileSync(launcher, [
    "@echo off",
    `set "MAGIC_VIDEO_DATA_DIR=${dataDir}"`,
    `set "MAGIC_VIDEO_RES_DIR=${ROOT}"`,
    `start "" "${exe}" ${quotedArgs}`,
    "",
  ].join("\r\n"));
  console.log(`[bun] 通过 explorer ShellExecute 启动（规避工具链 DLL 注入导致的白屏）`);
  // explorer.exe 在 ShellExecute 后会立即返回，退出码在部分系统上为 1（非失败信号），
  // 因此不按退出码判定；交给 .cmd 里的 start 异步拉起主程序即可。
  const proc = Bun.spawn({
    cmd: ["explorer.exe", launcher],
    cwd: ROOT,
    stdio: ["ignore", "ignore", "ignore"],
  });
  await proc.exited;
  console.log("[bun] 已请求启动 Magic Video 主窗口（explorer 脱离注入链）");
}

async function start(argv) {
  const { flags, forward } = splitFlags(argv);
  const exe = existsSync(EXE_RELEASE) ? EXE_RELEASE : (existsSync(EXE_DEBUG) ? EXE_DEBUG : await build("release"));
  const dataDir = flags.has("--local") ? path.join(ROOT, "data") : REAL_DATA;
  console.log(`[bun] start 数据目录：${dataDir}`);
  await run(exe, forward, {
    env: envOf({ MAGIC_VIDEO_DATA_DIR: dataDir, MAGIC_VIDEO_RES_DIR: ROOT }),
  });
}

async function daemon(argv) {
  const { flags, forward } = splitFlags(argv);
  const exe = existsSync(EXE_RELEASE) ? EXE_RELEASE : (existsSync(EXE_DEBUG) ? EXE_DEBUG : await build("release"));
  const dataDir = flags.has("--local") ? path.join(ROOT, "data") : REAL_DATA;
  await run(exe, ["--daemon", ...forward], {
    env: envOf({ MAGIC_VIDEO_DATA_DIR: dataDir, MAGIC_VIDEO_RES_DIR: ROOT }),
  });
}

async function packageApp(argv) {
  const args = argv.filter((item) => item !== "--");
  await run(findPython(), ["build_dist.py", ...args]);
}

async function test(argv) {
  const args = argv.filter((item) => item !== "--");
  await run(findPython(), ["run_changed_tests.py", ...args]);
}

// 标准测试库：所有需要真实数据形态的检查都用它，绝不读正库 D:\magicvideo。
// 同步脚本以 mode=ro 打开正库做 backup，只写 data/_test。
async function testData(argv) {
  const args = argv.filter((item) => item !== "--");
  await run(findPython(), ["scripts/sync_test_db.py", ...args]);
}

// 用标准测试库启动主程序（UI 检查 / 手动验证），DB 与封面都在 data/_test。
async function testApp(argv) {
  const { flags, forward } = splitFlags(argv);
  const exe = existsSync(EXE_DEBUG) ? EXE_DEBUG : await build("debug");
  const dataDir = path.join(ROOT, "data", "_test");
  if (!existsSync(path.join(dataDir, "library.db"))) {
    await testData([]);
  }
  const exeArgs = [...forward];
  if (!flags.has("--no-devtools")) exeArgs.push("--debug");
  console.log(`[bun] 测试库数据目录：${dataDir}（正库只读、不会被写入）`);
  await run(exe, exeArgs, {
    env: envOf({ MAGIC_VIDEO_DATA_DIR: dataDir, MAGIC_VIDEO_RES_DIR: ROOT }),
  });
}

// React 前端源码检查与构建：入口统一收在 tasks.mjs，bun run web:check / web:build 只做转发。
async function webCheck() {
  await run("bunx", ["tsc", "-p", path.join(ROOT, "web-react", "tsconfig.json")]);
}

async function webBuild() {
  await run("bunx", ["vite", "build", "--config", path.join(ROOT, "web-react", "vite.config.ts")]);
}

async function check() {
  const py = findPython();
  const rootPy = readdirSync(ROOT).filter((name) => name.endsWith(".py"));
  await run(py, ["-m", "compileall", "-q", path.join(ROOT, "tests"), ...rootPy]);
  await webCheck();
}

async function selftest(argv) {
  const { flags } = splitFlags(argv);
  const exe = flags.has("--release") ? EXE_RELEASE : EXE_DEBUG;
  if (!existsSync(exe)) fail(`找不到 ${exe}，先跑 bun run build:debug`);
  const tmp = mkdtempSync(path.join(tmpdir(), "magicvideo-selftest-"));
  await run(exe, ["--selftest"], {
    env: envOf({ MAGIC_VIDEO_DATA_DIR: tmp, MAGIC_VIDEO_RES_DIR: ROOT }),
  });
  const reportPath = path.join(tmp, "selftest.json");
  if (existsSync(reportPath)) {
    const report = JSON.parse(readFileSync(reportPath, "utf8"));
    console.log(`[bun] selftest ok=${report.ok} version=${report.version} backend=${report.backend}`);
  }
}

function help() {
  console.log(`Magic Video 命令（Bun 入口，生产产物零 Python 运行时）：

  bun dev                      debug 构建 + data/dev 隔离空库 + DevTools（explorer 启动，避免白屏）
  bun dev --real               直接连 D:\\magicvideo（调试写入会进真实历史）
  bun dev --release            release 构建后仍按 debug 方式启动
  bun dev --no-devtools        不自动打开 DevTools
  bun dev --direct             阻塞式直接启动（需要终端日志时用；工具链里可能白屏）
  bun start                    启动 Rust 主程序（真实库）
  bun start --local            使用项目内 data/ 调试库
  bun daemon                   启动托盘守护
  bun run build                仅 cargo release 构建
  bun run build:debug          仅 cargo debug 构建
  bun run package              构建 ZIP + MSI（可追加 --no-msi / --skip-build）
  bun run test                 增量单测（可追加 --list / --module tests.test_x）
  bun run test:db              从正库只读快照同步标准测试库 data/_test（含封面）
  bun run test:app             用标准测试库启动主程序做 UI 检查（正库零写入）
  bun run web:check            React/TypeScript 类型检查
  bun run web:build            构建 React 前端到 web/（构建产物随包分发）
  bun run check                compileall + TypeScript 类型检查
  bun run selftest             对构建产物跑 --selftest
  bun run restore -- --dry-run 预览从 11/19 备份恢复被污染的业务表（不写库）
  bun run restore              事务恢复 watched_list / media_files / 进度 / 会话 / 目录

测试库铁律：所有需要真实数据形态的 UI 检查一律读 data/_test/library.db；
bun run test:db 以 mode=ro 打开正库做快照，只写测试库，不碰正库一个字节。
dev 默认用 data/dev 隔离空库（Rust 自动 init_db），--real 才会连真实库。`);
}

const [command, ...args] = process.argv.slice(2);
if (!command || command === "--help" || command === "-h" || command === "help") {
  help();
} else {
  const actions = {
    dev,
    start,
    daemon,
    build: () => build("release"),
    "build:debug": () => build("debug"),
    "package": packageApp,
    test,
    "test:db": testData,
    "test:app": testApp,
    "web:check": webCheck,
    "web:build": webBuild,
    check,
    selftest,
    restore: () => run(process.execPath, ["scripts/restore.mjs", ...args]),
  };
  const action = actions[command];
  if (!action) fail(`未知命令：${command}（用 bun run --help 查看）`);
  await action(args);
}
