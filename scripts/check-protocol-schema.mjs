#!/usr/bin/env node

// 协议 schema 漂移门禁：TS 侧协议类型（packages/shared-ui/src/types/generated/）
// 由 ts-rs 从 crates/core/src/agent/types.rs 生成，必须与 Rust 源同步入库。
// 重跑 export_bindings 后 git 工作区若在 generated/ 下出现漂移，说明有
// StreamEvent/wire 类型变更未重新生成提交。新增变体流程见
// docs/REMAINING_TECH_DEBT.md §11。

import { execFileSync } from "node:child_process";

const GENERATED_DIR = "packages/shared-ui/src/types/generated";

function run(command, args) {
  return execFileSync(command, args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
}

// 1) 重新生成（ts-rs 的 export_bindings 测试把绑定写盘）。
run("cargo", ["test", "-p", "dtcloud-code-core", "export_bindings"]);

// 2) 生成后 generated/ 下必须零漂移：有输出即存在未提交的协议变更
//（含新增未跟踪的生成文件）。
const status = run("git", ["status", "--porcelain", "--", GENERATED_DIR]);
if (status.trim()) {
  console.error(
    `protocol schema drift detected in ${GENERATED_DIR}:\n${status}\n` +
      "修复：cargo test -p dtcloud-code-core export_bindings 重新生成后提交；" +
      "若为有意变更，按 docs/REMAINING_TECH_DEBT.md §11 接线三端消费面。",
  );
  process.exit(1);
}
console.log(`protocol schema ok: ${GENERATED_DIR} in sync with Rust sources`);
