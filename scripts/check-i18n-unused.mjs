#!/usr/bin/env node
// i18n 未使用 key 检测：扫描各端资源文件，标记源码中从未引用的 key。
// 现有 resources.test 只测双语对齐；本脚本补"冗余 key"维度。
// 用法：node scripts/check-i18n-unused.mjs [--strict]
// 默认仅报告（exit 0）：动态拼接 key（如 t(`settings.ctx${x}`)）无法静态
// 证明引用，直接阻断会产生误报；--strict 供人工复核后的一次性清理用。

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const strict = process.argv.includes("--strict");

const TARGETS = [
  { name: "shared-ui", dir: "packages/shared-ui/src" },
  { name: "webui", dir: "webui/src" },
  { name: "desktop", dir: "desktop/src" },
];

// 已知由**动态拼接**构造的 key 前缀：静态扫描无法证明引用，但它们在运行时
// 确实被使用。逐一核对过出处，删除会让界面显示原始 key：
//
// - `settings.daemon.mode_${value}` / `settings.daemon.mode_${value}_desc`
//   → desktop/src/components/settings/SettingsConnectionSection.tsx:145,148
// - `spec.errors.SPEC_*`（后端错误码直接拼进命名空间）
//   → desktop/src/lib/utils.ts `parseCommandError(e, "spec.errors")`
//
// 只放经人工确认的动态前缀；新增一项必须附出处，否则就等于放宽门禁。
const DYNAMIC_KEY_PREFIXES = [/^settings\.daemon\.mode_/, /^spec\.errors\.SPEC_/];

/** 该 key 是否属于已知动态拼接（静态扫描的误报源）。 */
export function isDynamicKey(key) {
  return DYNAMIC_KEY_PREFIXES.some((pattern) => pattern.test(key));
}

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

/**
 * 三端的源码合并成一份文本。
 *
 * **必须跨包比对**：`desktop` / `webui` 会直接使用 `shared-ui` 资源里的 key
 * （例如 `desktop/src/components/chat/ChatPanel.tsx` 里写死
 * `t("chat.emptyHint")`）。只拿本包源码比对，这些 key 就会被判成「未使用」——
 * 这正是 #248 删掉 21 个仍在用的 key、导致桌面端直接显示原始 key 字符串的
 * 根因。
 */
function allSourceText() {
  return TARGETS.map(({ dir }) => sourceText(join(root, dir))).join("\n");
}

/**
 * key 是否被使用（含宽松匹配与已知动态拼接）。
 *
 * 宽松匹配：完整 key 或**末段**出现在源码里即算引用——末段匹配会带来
 * 假阴性（少报），但 i18n 门禁的失效方向必须是「少报」，宁可漏一个真死 key，
 * 也不能误删一个在用的（后果是界面直接崩成 key 字符串）。
 */
export function isKeyReferenced(key, sourceText) {
  if (isDynamicKey(key)) return true;
  return sourceText.includes(key) || sourceText.includes(key.split(".").pop());
}

function main() {
  const text = allSourceText();
  let unusedTotal = 0;
  for (const { name, dir } of TARGETS) {
    const zh = join(root, dir, "i18n/zh-CN.json");
    let keys;
    try {
      keys = loadKeys(zh);
    } catch {
      continue; // 无资源文件的端跳过
    }
    const unused = keys.filter((key) => !isKeyReferenced(key, text));
    if (unused.length) {
      unusedTotal += unused.length;
      console.warn(`[${name}] ${unused.length} 个未使用 key（跨三端源码 + 末段宽松匹配后仍无引用）：`);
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
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
