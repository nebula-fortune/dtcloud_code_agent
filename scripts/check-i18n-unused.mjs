#!/usr/bin/env node
// i18n 未使用 key 检测：扫描各端资源文件，标记源码中从未引用的 key。
// 现有 resources.test 只测双语对齐；本脚本补"冗余 key"维度。
// 用法：node scripts/check-i18n-unused.mjs [--strict]
// 默认仅报告（exit 0）：动态拼接 key（如 t(`settings.ctx${x}`)）无法静态
// 证明引用，直接阻断会产生误报；--strict 供人工复核后的一次性清理用。

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const strict = process.argv.includes("--strict");

const TARGETS = [
  { name: "shared-ui", dir: "packages/shared-ui/src" },
  { name: "webui", dir: "webui/src" },
  { name: "desktop", dir: "desktop/src" },
];

function loadKeys(file) {
  const flat = (obj, prefix = "") =>
    Object.entries(obj).flatMap(([k, v]) =>
      v && typeof v === "object" ? flat(v, `${prefix}${k}.`) : [`${prefix}${k}`],
    );
  return flat(JSON.parse(readFileSync(file, "utf8")));
}

function sourceText(dir) {
  let chunks = [];
  const walk = (p) => {
    for (const name of readdirSync(p)) {
      if (name === "i18n" || name === "node_modules" || name.startsWith(".")) continue;
      const full = join(p, name);
      if (statSync(full).isDirectory()) walk(full);
      else if (/\.(ts|tsx)$/.test(name) && !/\.test\.(ts|tsx)$/.test(name)) {
        chunks.push(readFileSync(full, "utf8"));
      }
    }
  };
  walk(dir);
  return chunks.join("\n");
}

let unusedTotal = 0;
for (const { name, dir } of TARGETS) {
  const zh = join(root, dir, "i18n/zh-CN.json");
  let keys;
  try {
    keys = loadKeys(zh);
  } catch {
    continue; // 无资源文件的端跳过
  }
  const text = sourceText(join(root, dir));
  const unused = keys.filter((key) => !text.includes(key) && !text.includes(key.split(".").pop()));
  if (unused.length) {
    unusedTotal += unused.length;
    console.warn(`[${name}] ${unused.length} 个未使用 key（按末段宽松匹配后仍无引用）：`);
    for (const key of unused.slice(0, 20)) console.warn(`  ${key}`);
    if (unused.length > 20) console.warn(`  … 共 ${unused.length} 个`);
  } else {
    console.log(`[${name}] 无未使用 key`);
  }
}

if (unusedTotal > 0) {
  const hint = `
共 ${unusedTotal} 个疑似未使用 key（含动态拼接可能的误报）；复核后删除，或加 --strict 强制失败。`;
  if (strict) {
    console.error(hint);
    process.exit(1);
  }
  console.warn(hint);
}
