#!/usr/bin/env node
// 棘轮门禁（ratchet gate）：指定"只许变好"的指标基线，当前值超基线即失败。
// 移植自 AtomCode 的"产品目录字面量只许减少"门禁思路——防隐性债务回潮。
//
// 语义：
//   当前值 >  基线 → 失败（本 PR 引入了新债务；如确属合理，先在 PR 里
//                     说明并 `node scripts/check-ratchet.mjs --update` 重设基线）
//   当前值 == 基线 → 通过
//   当前值 <  基线 → 通过，并自动下调基线文件（收紧后的基线随本次改动提交）
//
// 基线文件 scripts/ratchet-baseline.json 由脚本自身维护，勿手改。

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, "..");
const BASELINE_PATH = path.join(SCRIPT_DIR, "ratchet-baseline.json");

// ── 指标定义 ────────────────────────────────────────────────────────────────
// 每个指标声明扫描根、文件后缀与计数函数。测试产物（tests/ 目录、*.test.*
// / *.spec.* / tests.rs / _tests.rs）与 Rust 的 #[cfg(test)] 模块体不计入。

const RATCHETS = [
  {
    name: "unwrap_expect_prod",
    description: "Rust 生产代码中的 .unwrap()/.expect()（AGENTS.md 禁止新增）",
    roots: ["crates"],
    suffixes: [".rs"],
    testFile: isRustTestFile,
    strip: stripRustTestModules,
    count: countUnwrapExpect,
  },
  {
    name: "todo_fixme",
    description: "生产代码中的 TODO/FIXME 标记",
    roots: ["crates", "webui/src", "desktop/src", "packages"],
    suffixes: [".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs"],
    testFile: isTestFile,
    strip: stripRustTestModules,
    count: countTodoFixme,
  },
];

// ── 计数助手（导出供单测） ──────────────────────────────────────────────────

export function stripRustTestModules(source) {
  // 约定：测试模块在文件尾部以顶层 `#[cfg(test)]\nmod ...` 出现。只切
  // "顶格 #[cfg(test)] + 下一行顶格 mod "这一种形态——切多了会把生产代码
  // 误排除（放宽基线），切少了只是保守多计（方向上永不误报减少）。
  const match = source.match(/^#\[cfg\(test\)\]\r?\n^mod /m);
  if (!match) return source;
  return source.slice(0, match.index);
}

export function countUnwrapExpect(rustSource) {
  const matches = rustSource.match(/\.unwrap\(\)|\.expect\(/g);
  return matches ? matches.length : 0;
}

export function countTodoFixme(source) {
  const matches = source.match(/\b(?:TODO|FIXME)\b/g);
  return matches ? matches.length : 0;
}

function isRustTestFile(filePath) {
  const base = path.basename(filePath);
  return base === "tests.rs" || /_tests\.rs$/.test(base) || filePath.includes(`${path.sep}tests${path.sep}`);
}

function isTestFile(filePath) {
  if (filePath.endsWith(".rs")) return isRustTestFile(filePath);
  const base = path.basename(filePath);
  return (
    /\.(?:test|spec)\.[cm]?[jt]sx?$/.test(base) ||
    filePath.includes(`${path.sep}__tests__${path.sep}`) ||
    filePath.includes(`${path.sep}tests${path.sep}`) ||
    filePath.includes(`${path.sep}e2e${path.sep}`)
  );
}

// ── 文件遍历 ────────────────────────────────────────────────────────────────

function* walk(root, suffixes, testFile) {
  let entries;
  try {
    entries = fs.readdirSync(root, { withFileTypes: true });
  } catch {
    return; // 根不存在（如尚未克隆的子目录）时静默跳过
  }
  for (const entry of entries) {
    if (entry.name === "node_modules" || entry.name === "target" || entry.name === "dist") continue;
    const full = path.join(root, entry.name);
    if (entry.isDirectory()) {
      yield* walk(full, suffixes, testFile);
    } else if (entry.isFile()) {
      if (!suffixes.some((suffix) => entry.name.endsWith(suffix))) continue;
      if (testFile(full)) continue;
      yield full;
    }
  }
}

export function collectCounts(repoRoot = REPO_ROOT) {
  const result = {};
  for (const ratchet of RATCHETS) {
    let total = 0;
    for (const rootRel of ratchet.roots) {
      const root = path.join(repoRoot, rootRel);
      for (const file of walk(root, ratchet.suffixes, ratchet.testFile)) {
        let source;
        try {
          source = fs.readFileSync(file, "utf8");
        } catch {
          continue;
        }
        total += ratchet.count(ratchet.strip(source));
      }
    }
    result[ratchet.name] = total;
  }
  return result;
}

// ── 基线维护与 CLI ──────────────────────────────────────────────────────────

function readBaseline() {
  try {
    return JSON.parse(fs.readFileSync(BASELINE_PATH, "utf8"));
  } catch {
    return null;
  }
}

function writeBaseline(counts) {
  const payload = {
    ratchets: counts,
    updated: new Date().toISOString(),
  };
  fs.writeFileSync(BASELINE_PATH, `${JSON.stringify(payload, null, 2)}\n`);
}

function main() {
  const update = process.argv.includes("--update");
  const counts = collectCounts();

  if (update) {
    writeBaseline(counts);
    console.log("ratchet baseline updated:");
    for (const ratchet of RATCHETS) {
      console.log(`  ${ratchet.name} = ${counts[ratchet.name]}  (${ratchet.description})`);
    }
    return;
  }

  const baseline = readBaseline();
  if (!baseline) {
    console.error("ratchet baseline missing; run `node scripts/check-ratchet.mjs --update` to bootstrap");
    process.exitCode = 1;
    return;
  }

  let failed = false;
  let tightened = false;
  for (const ratchet of RATCHETS) {
    const previous = baseline.ratchets[ratchet.name];
    const current = counts[ratchet.name];
    if (previous === undefined) {
      console.error(`ratchet ${ratchet.name}: no baseline entry; run --update`);
      failed = true;
      continue;
    }
    if (current > previous) {
      console.error(`ratchet ${ratchet.name}: ${previous} → ${current} (increased; ${ratchet.description})`);
      console.error(`  if the increase is intentional, justify it in the PR and run:`);
      console.error(`  node scripts/check-ratchet.mjs --update`);
      failed = true;
    } else if (current < previous) {
      console.log(`ratchet ${ratchet.name}: ${previous} → ${current} (tightened; baseline auto-lowered)`);
      tightened = true;
    } else {
      console.log(`ratchet ${ratchet.name}: ${current} (ok)`);
    }
  }

  if (failed) {
    process.exitCode = 1;
    return;
  }
  if (tightened) {
    writeBaseline(counts);
    console.log("ratchet baseline tightened in scripts/ratchet-baseline.json (commit it with your change)");
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
