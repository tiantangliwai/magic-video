// 从 11/19 备份恢复被 parity 污染的真实库业务表（事务一次性写入）。
// 用法：bun run restore -- --dry-run   # 预览
//       bun run restore               # 执行
import { existsSync } from "node:fs";
import { Database } from "bun:sqlite";

const TARGET = process.env.MV_RESTORE_TARGET || "D:/magicvideo/library.db";
const SOURCE = process.env.MV_RESTORE_SOURCE || "D:/magicvideo/library.db.bak-20261119-112612";
const TABLES = ["watched_list", "media_files", "watch_progress", "watch_sessions", "directories"];
const dryRun = process.argv.includes("--dry-run");

function fail(message) {
  console.error(`[restore] ${message}`);
  process.exit(1);
}

function columns(db, table) {
  return db.query(`PRAGMA table_info("${table}")`).all().map((row) => row.name);
}

if (!existsSync(SOURCE)) fail(`备份不存在：${SOURCE}`);
if (!existsSync(TARGET)) fail(`目标库不存在：${TARGET}`);

const source = new Database(SOURCE, { readonly: true });
const target = new Database(TARGET, { readonly: dryRun });
target.exec("PRAGMA busy_timeout = 5000");
if (!dryRun) target.exec("PRAGMA foreign_keys = OFF");

const plan = [];
for (const table of TABLES) {
  const srcCols = columns(source, table);
  const dstCols = columns(target, table);
  if (!srcCols.length) fail(`备份缺少表：${table}`);
  if (srcCols.join("|") !== dstCols.join("|")) {
    fail(`${table} 列结构不一致：source=[${srcCols}] target=[${dstCols}]`);
  }
  const srcCount = source.query(`SELECT COUNT(*) AS n FROM "${table}"`).get().n;
  const dstCount = target.query(`SELECT COUNT(*) AS n FROM "${table}"`).get().n;
  const samples = target.query(`SELECT * FROM "${table}" LIMIT 2`).all();
  plan.push({ table, cols: srcCols, srcCount, dstCount, samples });
  console.log(`[restore] ${table.padEnd(16)} 当前 ${String(dstCount).padStart(4)} -> 备份 ${String(srcCount).padStart(4)}`);
  for (const sample of samples) {
    console.log(`[restore]   将清除: ${JSON.stringify(sample).slice(0, 180)}`);
  }
}

if (dryRun) {
  console.log("[restore] dry-run 完成，未写入任何数据。");
  source.close();
  target.close();
  process.exit(0);
}

try {
  target.exec("BEGIN IMMEDIATE");
  for (const { table, cols, srcCount } of plan) {
    target.exec(`DELETE FROM "${table}"`);
    const select = source.query(`SELECT ${cols.join(", ")} FROM "${table}"`);
    const insert = target.prepare(
      `INSERT INTO "${table}" (${cols.join(", ")}) VALUES (${cols.map(() => "?").join(", ")})`
    );
    let written = 0;
    for (const row of select.all()) {
      insert.run(...cols.map((c) => row[c] ?? null));
      written += 1;
    }
    if (written !== srcCount) throw new Error(`${table} 写入 ${written} 行，期望 ${srcCount} 行`);
    console.log(`[restore] 已恢复 ${table}: ${written} 行`);
  }
  target.exec("COMMIT");
  console.log("[restore] 事务提交完成。");
} catch (error) {
  try { target.exec("ROLLBACK"); } catch {}
  fail(`恢复失败，已回滚：${error.message}`);
} finally {
  source.close();
  target.close();
}

const verify = new Database(TARGET, { readonly: true });
for (const table of TABLES) {
  const n = verify.query(`SELECT COUNT(*) AS n FROM "${table}"`).get().n;
  console.log(`[restore] 校验 ${table.padEnd(16)} = ${n}`);
}
verify.close();
