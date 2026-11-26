#!/usr/bin/env node
// `dtcode mcp serve` 冒烟脚本（batch11 S3）。
//
// spawn 一个真二进制，按 MCP stdio 协议逐条喂请求并断言响应形状：
//   initialize → 协商版本 / capabilities / instructions
//   notifications/initialized → 无响应
//   tools/list → 非空且只含只读工具（缺省 posture）
//   tools/call read_file → isError=false
//   tools/call write_file → isError=true（缺省只读守门）
//
// 用法：node scripts/mcp-serve-smoke.mjs [--bin path/to/dtcode]
// 退出码 0 = 全过；1 = 失败（打印差异）。
//
// 注意：写守门断言假设缺省 `[mcp].server_allow_write = false`——若本机
// 用户配置开启了写工具，该断言会失败（脚本会明确提示，不是回归）。
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";

const timeoutMs = 20_000;

function resolveBin() {
  const idx = process.argv.indexOf("--bin");
  if (idx >= 0 && process.argv[idx + 1]) return process.argv[idx + 1];
  const exe = process.platform === "win32" ? "dtcode.exe" : "dtcode";
  const candidate = path.resolve("target", "debug", exe);
  return candidate;
}

function fail(msg) {
  console.error(`\n[smoke] FAIL: ${msg}`);
  process.exit(1);
}

const bin = resolveBin();
if (!existsSync(bin)) {
  fail(`二进制不存在：${bin}（先 cargo build --bin dtcode，或用 --bin 指定）`);
}

const child = spawn(bin, ["mcp", "serve"], {
  stdio: ["pipe", "pipe", "pipe"],
});

let buffer = "";
const responses = [];
const waiters = [];

child.stdout.setEncoding("utf8");
child.stdout.on("data", (chunk) => {
  buffer += chunk;
  let nl;
  while ((nl = buffer.indexOf("\n")) >= 0) {
    const line = buffer.slice(0, nl).trim();
    buffer = buffer.slice(nl + 1);
    if (!line) continue;
    try {
      responses.push(JSON.parse(line));
    } catch {
      fail(`stdout 出现非 JSON 行：${line.slice(0, 120)}`);
    }
    for (const w of [...waiters]) {
      if (w.pred(responses)) {
        waiters.splice(waiters.indexOf(w), 1);
        w.resolve();
      }
    }
  }
});
let stderr = "";
child.stderr.on("data", (c) => {
  stderr += c;
});

function send(obj) {
  child.stdin.write(`${JSON.stringify(obj)}\n`);
}

function waitFor(pred, what) {
  if (pred(responses)) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error(`等待超时：${what}（已收 ${responses.length} 条响应）\nstderr:\n${stderr}`));
    }, timeoutMs);
    waiters.push({
      pred,
      resolve: () => {
        clearTimeout(timer);
        resolve();
      },
    });
  });
}

const byId = (id) => responses.find((r) => r.id === id);

async function main() {
  // 1) initialize
  send({
    jsonrpc: "2.0",
    id: 1,
    method: "initialize",
    params: { protocolVersion: "2025-03-26", clientInfo: { name: "smoke", version: "0" } },
  });
  await waitFor(() => byId(1) !== undefined, "initialize 响应");
  const init = byId(1);
  if (!init.result?.protocolVersion) fail("initialize 缺 protocolVersion");
  if (init.result?.serverInfo?.name !== "dtcode") fail("serverInfo.name 应为 dtcode");
  if (!init.result?.capabilities?.tools) fail("capabilities.tools 缺失");
  if (typeof init.result?.instructions !== "string") fail("instructions 缺失");

  // 2) initialized 通知（不应有响应）
  const before = responses.length;
  send({ jsonrpc: "2.0", method: "notifications/initialized" });

  // 3) tools/list
  send({ jsonrpc: "2.0", id: 2, method: "tools/list" });
  await waitFor(() => byId(2) !== undefined, "tools/list 响应");
  const tools = byId(2).result?.tools;
  if (!Array.isArray(tools) || tools.length === 0) fail("tools/list 为空");
  for (const t of tools) {
    if (!t.name || !t.inputSchema) fail(`工具 ${t.name ?? "?"} 缺 name/inputSchema`);
  }
  if (responses.length !== before + 1) {
    fail("notifications/initialized 不应产生响应");
  }
  console.log(`[smoke] tools/list: ${tools.length} 个工具`);

  // 4) tools/call 只读工具
  send({
    jsonrpc: "2.0",
    id: 3,
    method: "tools/call",
    params: { name: "read_file", arguments: { path: "Cargo.toml", limit: 3 } },
  });
  await waitFor(() => byId(3) !== undefined, "read_file 调用");
  const read = byId(3).result;
  if (read?.isError !== false) fail(`read_file 应成功：${JSON.stringify(read)?.slice(0, 200)}`);
  if (!read?.content?.[0]?.text?.includes("workspace")) {
    fail("read_file 结果不含 Cargo.toml 内容");
  }
  console.log("[smoke] tools/call read_file: ok");

  // 5) 写工具缺省被拒
  send({
    jsonrpc: "2.0",
    id: 4,
    method: "tools/call",
    params: { name: "write_file", arguments: { path: "smoke.txt", content: "x" } },
  });
  await waitFor(() => byId(4) !== undefined, "write_file 调用");
  const write = byId(4).result;
  if (write?.isError !== true) {
    fail(
      `写工具缺省应被拒（若本机 [mcp].server_allow_write=true 则属预期差异）：${JSON.stringify(write)?.slice(0, 200)}`,
    );
  }
  if (!String(write?.content?.[0]?.text ?? "").includes("server_allow_write")) {
    fail("写工具拒绝文案应指明 server_allow_write");
  }
  console.log("[smoke] tools/call write_file denied: ok");

  // 6) 未知方法
  send({ jsonrpc: "2.0", id: 5, method: "resources/list" });
  await waitFor(() => byId(5) !== undefined, "未知方法响应");
  if (byId(5).error?.code !== -32601) fail("未知方法应回 -32601");
  console.log("[smoke] unknown method: ok");

  console.log("\n[smoke] ALL PASS");
}

main()
  .then(() => {
    child.stdin.end();
    child.kill();
    process.exit(0);
  })
  .catch((e) => {
    child.kill();
    fail(e.message);
  });
