/**
 * turn 协议类型 = Rust 生成镜像（ts-rs → ./generated/，来源
 * crates/core/src/agent/types.rs）。本文件只保留派生 helper；
 * 新增状态/字段流程见 docs/REMAINING_TECH_DEBT.md §11。
 */
import type { TurnStatus } from "./generated/TurnStatus";

export type { TurnCommand } from "./generated/TurnCommand";
export type { TurnStatus } from "./generated/TurnStatus";
export type { TurnSummary } from "./generated/TurnSummary";

export function isTurnActive(status: TurnStatus | null): boolean {
  return status === "running" || status === "waiting";
}

export function isTurnTerminal(status: TurnStatus | null): boolean {
  return status === "failed" || status === "cancelled" || status === "completed";
}
