export type { Message, ToolAnnotation } from "@dtcloud/shared-ui/types/chat";

export interface SessionSummary {
  id: string;
  taskSummary: string;
  status: "running" | "idle" | "saved";
  model: string;
  updatedAt: string;
  messageCount: number;
  turnCount: number;
  recoveryPoint: string;
}

export type { TurnCommand, TurnSummary } from "@dtcloud/shared-ui/types/turn";

/**
 * SSE 线上事件类型 = canonical ChatStreamEvent 的生成镜像（ts-rs 单一来源，
 * 见 packages/shared-ui/src/types/chat.ts 与 docs/REMAINING_TECH_DEBT.md §11）。
 * 仅 lib/api 解析层使用；useChat 以上统一走 canonical 类型。
 */
export type { ChatStreamEvent as StreamEvent } from "@dtcloud/shared-ui/types/chat";

export type AppMode = "build" | "plan";

export type SidebarPanel =
  | "explorer"
  | "search"
  | "git"
  | "skills"
  | "rules"
  | "memories"
  | "mcp"
  | "tools"
  | "automations"
  | "subagents"
  | "settings"
  | "sessions";
