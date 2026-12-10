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
  // 逐块移除**顶格** `#[cfg(test)]` 修饰的 `mod`，只删模块体本身，保留其
  // 前后的全部内容。
  //
  // 旧实现是「从第一个顶格 cfg(test) 切到文件尾」。问题：若生产代码出现在
  // 测试模块**之后**（中段插入测试模块、或测试后又有 impl），那部分会被一起
  // 排除 → 计数偏低 → 棘轮把基线自动收紧 → 真实债务反而被掩盖。棘轮唯一
  // 允许的失效方向是「多计」。
  //
  // 模块体边界用**Rust 感知的大括号配平**定位：跳过行/块注释（可嵌套）、
  // 普通字符串与转义、原始字符串 `r#"…"#`（可含顶格 `}`）、字节/字符字面量。
  // 只用「顶格 `}` 单独成行」做判断会被测试里 `const SRC: &str = r#"…"#`
  // 这类内嵌代码样例骗到（提前收手 = 测试代码留在计数里 = 假失败）。
  // 配不平则整块放弃剥离（原样保留 = 多计，安全方向）。
  const ranges = [];
  let from = 0;
  while (from < source.length) {
    const header = findCfgTestModule(source, from);
    if (!header) break;
    const end = moduleEnd(source, header.bodyStart);
    if (end === null) break;
    ranges.push([header.attrStart, end]);
    from = end;
  }
  if (ranges.length === 0) return source;
  let out = "";
  let cursor = 0;
  for (const [start, end] of ranges) {
    out += source.slice(cursor, start);
    cursor = end;
  }
  return out + source.slice(cursor);
}

/**
 * 查找从 `from` 起的下一个顶格 `#[cfg(test)] mod …`。
 * 命中返回 `{ attrStart, bodyStart }`（`bodyStart` 是模块体 `{` 的下标）。
 */
function findCfgTestModule(source, from) {
  const re = /^#\[cfg\(\s*(?:test\b|all\(\s*test\b|any\(\s*test\b)[^\n]*/gm;
  re.lastIndex = from;
  let match;
  while ((match = re.exec(source)) !== null) {
    const attrStart = match.index;
    let cursor = scanAttributeEnd(source, attrStart);
    if (cursor === null) continue;
    // 跳过属性/注释/空白，直到 `mod`
    for (;;) {
      cursor = skipTrivia(source, cursor);
      if (cursor === null) break;
      if (source.startsWith("#[", cursor)) {
        cursor = scanAttributeEnd(source, cursor);
        if (cursor === null) break;
        continue;
      }
      break;
    }
    if (cursor === null) continue;
    const modMatch = /^mod\s+[A-Za-z_][A-Za-z0-9_]*/.exec(source.slice(cursor, cursor + 256));
    if (!modMatch) continue;
    // 只处理带模块体的 `mod X {`；`mod X;`（外部文件）无体可剥。
    const afterMod = cursor + modMatch[0].length;
    const rest = skipTrivia(source, afterMod);
    if (rest === null || source[rest] !== "{") continue;
    return { attrStart, bodyStart: rest };
  }
  return null;
}

/** 跳过 `#[…]` 属性，返回 `]` 之后的下标。 */
function scanAttributeEnd(source, attrStart) {
  if (!source.startsWith("#[", attrStart)) return null;
  let depth = 0;
  for (let i = attrStart + 1; i < source.length; i += 1) {
    const ch = source[i];
    if (ch === '"') {
      const next = skipString(source, i);
      if (next === null) return null;
      i = next - 1;
      continue;
    }
    if (ch === "[") depth += 1;
    else if (ch === "]") {
      depth -= 1;
      if (depth === 0) return i + 1;
    }
  }
  return null;
}

/** 跳过空白与注释（行注释、可嵌套块注释）。 */
function skipTrivia(source, from) {
  let i = from;
  while (i < source.length) {
    const ch = source[i];
    if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") {
      i += 1;
      continue;
    }
    if (source.startsWith("//", i)) {
      const nl = source.indexOf("\n", i);
      i = nl === -1 ? source.length : nl + 1;
      continue;
    }
    if (source.startsWith("/*", i)) {
      i = skipBlockComment(source, i);
      if (i === null) return null;
      continue;
    }
    break;
  }
  return i;
}

/** 从 `openBrace` 开始配平大括号，返回模块体结束后的下标（跳过注释与字面量）。 */
function moduleEnd(source, openBrace) {
  let depth = 0;
  let i = openBrace;
  while (i < source.length) {
    const ch = source[i];
    if (ch === "/" && source[i + 1] === "/") {
      const nl = source.indexOf("\n", i);
      i = nl === -1 ? source.length : nl + 1;
      continue;
    }
    if (ch === "/" && source[i + 1] === "*") {
      i = skipBlockComment(source, i);
      if (i === null) return null;
      continue;
    }
    if (ch === "r" || ch === "b" || ch === "c") {
      const next = skipRawOrByteString(source, i);
      if (next !== null) {
        i = next;
        continue;
      }
    }
    if (ch === '"') {
      const next = skipString(source, i);
      if (next === null) return null;
      i = next;
      continue;
    }
    if (ch === "'") {
      const next = skipCharLiteral(source, i);
      i = next === null ? i + 1 : next; // null = 生命周期标注，当普通字符跳过
      continue;
    }
    if (ch === "{") depth += 1;
    else if (ch === "}") {
      depth -= 1;
      if (depth === 0) return i + 1;
    }
    i += 1;
  }
  return null;
}

/** `r"…"` / `r#"…"#` / `b"…"` / `br#"…"#` / `c"…"` 的结束下标；非此类返回 null。 */
function skipRawOrByteString(source, from) {
  let i = from;
  const isByteLike = source[i] === "b" || source[i] === "c";
  if (isByteLike) i += 1;
  if (source[i] === '"') return skipString(source, i); // b"…" / c"…"
  if (source[i] !== "r") return null;
  i += 1;
  let hashes = 0;
  while (source[i] === "#") {
    hashes += 1;
    i += 1;
  }
  if (source[i] !== '"') return null;
  const terminator = `"${"#".repeat(hashes)}`;
  const end = source.indexOf(terminator, i + 1);
  return end === -1 ? null : end + terminator.length;
}

/** 普通字符串的结束下标（处理 `\` 转义）。 */
function skipString(source, from) {
  let i = from + 1;
  while (i < source.length) {
    if (source[i] === "\\") {
      i += 2;
      continue;
    }
    if (source[i] === '"') return i + 1;
    i += 1;
  }
  return null;
}

/** 字符字面量的结束下标；是生命周期标注时返回 null。 */
function skipCharLiteral(source, from) {
  if (source[from + 1] === "\\") {
    let i = from + 2;
    while (i < source.length && source[i] !== "'") i += 1;
    return i < source.length ? i + 1 : null;
  }
  // 'a'（单字符）
  if (source[from + 2] === "'" && source[from + 1] !== "'") return from + 3;
  return null;
}

/** 可嵌套块注释的结束下标。 */
function skipBlockComment(source, from) {
  let depth = 0;
  let i = from;
  while (i < source.length) {
    if (source.startsWith("/*", i)) {
      depth += 1;
      i += 2;
      continue;
    }
    if (source.startsWith("*/", i)) {
      depth -= 1;
      i += 2;
      if (depth === 0) return i;
      continue;
    }
    i += 1;
  }
  return null;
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
