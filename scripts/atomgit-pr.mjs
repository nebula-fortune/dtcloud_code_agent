#!/usr/bin/env node

import { createApiClient, isMainModule, parseCredential } from "./atomgit-lib.mjs";

// 凭证解析 / 请求 / 主模块判定统一在 atomgit-lib.mjs；本文件只保留 PR
// 特有的命令参数校验与结果整形。
export { isMainModule, parseCredential };

const COMMAND_OPTIONS = {
  create: new Set(["title", "head", "base", "body"]),
  get: new Set(["number"]),
  merge: new Set(["number", "merge_method", "force"]),
};
const MERGE_METHODS = new Set(["merge", "squash", "rebase"]);

export function parseArgs(args) {
  const [command, ...rest] = args;
  const allowedOptions = COMMAND_OPTIONS[command];
  if (!allowedOptions) {
    throw new Error("usage: atomgit-pr.mjs <create|get|merge> [options]");
  }
  const options = {};
  for (let index = 0; index < rest.length; index += 1) {
    const item = rest[index];
    if (!item.startsWith("--")) {
      throw new Error(`unexpected argument: ${item}`);
    }
    const key = item.slice(2).replaceAll("-", "_");
    if (!allowedOptions.has(key)) {
      throw new Error(`unknown option for ${command}: ${item}`);
    }
    if (Object.hasOwn(options, key)) {
      throw new Error(`duplicate option: ${item}`);
    }
    const value = rest[index + 1];
    if (!value || value.startsWith("--")) {
      throw new Error(`missing value for ${item}`);
    }
    options[key] = value;
    index += 1;
  }
  if (options.merge_method && !MERGE_METHODS.has(options.merge_method)) {
    throw new Error("invalid --merge-method; expected merge, squash, or rebase");
  }
  if (options.force && options.force !== "true" && options.force !== "false") {
    throw new Error("invalid --force; expected true or false");
  }
  return { command, options };
}

export function summarizePull(pull) {
  return {
    number: pull.number ?? pull.id ?? null,
    title: pull.title ?? null,
    state: pull.state ?? pull.status ?? null,
    head: pull.head?.ref ?? pull.head?.label ?? pull.source_branch ?? null,
    base: pull.base?.ref ?? pull.base?.label ?? pull.target_branch ?? null,
    url: pull.html_url ?? pull.web_url ?? null,
    // state 是权威（AtomGit 的 get 响应对未合并 MR 返回 merged_at:""——
    // 空串非 null，不能拿 != null 判合并）；merge 命令路径由 run() 显式
    // 声明 state="merged"。
    merged: pull.state === "merged" || !!pull.merged_at,
  };
}

// 请求实现与凭证解析统一在共享库，环境变量沿用本脚本既有的 ATOMGIT_*。
const request = createApiClient({
  apiUrlEnv: "ATOMGIT_API_URL",
  ownerEnv: "ATOMGIT_OWNER",
  repoEnv: "ATOMGIT_REPO",
});

function required(options, key) {
  const value = options[key]?.trim();
  if (!value) throw new Error(`missing --${key.replaceAll("_", "-")}`);
  return value;
}

function pullNumber(options) {
  const number = required(options, "number");
  if (!/^[1-9]\d*$/.test(number)) {
    throw new Error("invalid --number; expected a positive integer");
  }
  return number;
}

async function run(command, options) {
  if (command === "create") {
    const pull = await request("/pulls", {
      method: "POST",
      body: {
        title: required(options, "title"),
        head: required(options, "head"),
        base: options.base || "master",
        body: options.body || "",
      },
    });
    return summarizePull(pull);
  }
  if (command === "get") {
    return summarizePull(await request(`/pulls/${pullNumber(options)}`));
  }
  if (command === "merge") {
    const number = pullNumber(options);
    const pull = await request(`/pulls/${number}/merge`, {
      method: "PUT",
      body: {
        merge_method: options.merge_method || "merge",
        force_merge: options.force === "true",
      },
    });
    return summarizePull({ number, ...pull, state: "merged", merged: pull.merged ?? true });
  }
  throw new Error("usage: atomgit-pr.mjs <create|get|merge> [options]");
}

export async function main(args = process.argv.slice(2)) {
  const { command, options } = parseArgs(args);
  const result = await run(command, options);
  process.stdout.write(`${JSON.stringify(result)}\n`);
}

if (isMainModule(import.meta.url, process.argv[1])) {
  main().catch((error) => {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  });
}
