export const TURN_STATUSES = [
  "queued",
  "running",
  "waiting",
  "failed",
  "cancelled",
  "completed",
] as const;

/** 跨客户端统一的单轮任务状态；尚未开始任何 turn 时使用 null。 */
export type TurnStatus = (typeof TURN_STATUSES)[number];

export interface TurnCommand {
  command: string;
  success: boolean;
  is_test: boolean;
}

export interface TurnSummary {
  duration_ms: number;
  rounds: number;
  tool_calls: number;
  prompt_tokens: number;
  completion_tokens: number;
  cached_tokens: number;
  files_changed: string[];
  commands: TurnCommand[];
}

export function isTurnActive(status: TurnStatus | null): boolean {
  return status === "running" || status === "waiting";
}

export function isTurnTerminal(status: TurnStatus | null): boolean {
  return status === "failed" || status === "cancelled" || status === "completed";
}
