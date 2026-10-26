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
 * SSE 线上事件类型：canonical ChatStreamEvent（@dtcloud/shared-ui/types/chat）
 * 的子类型，字段更严格（id/name/result/success 必有）。仅 lib/api 解析层使用；
 * useChat 以上统一走 canonical 类型。
 */
export type StreamEvent =
  | { type: "text"; data: string }
  | { type: "reasoning"; data: string }
  | { type: "tool_call"; data: { name: string; id: string; arguments: string } }
  | {
      type: "tool_result";
      data: { name: string; id: string; result: string; success: boolean };
    }
  | { type: "turn_summary"; data: import("@dtcloud/shared-ui/types/turn").TurnSummary }
  | { type: "done" }
  | { type: "error"; data: string };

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
  | "settings"
  | "sessions";
