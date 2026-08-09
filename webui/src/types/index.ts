export interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
  /** 持久层消息序号；仅已保存的历史消息具备，可作为分支边界。 */
  seq?: number;
  branchable?: boolean;
}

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

export interface ToolAnnotation {
  id: string;
  label: string;
  type: "call" | "result";
  success?: boolean;
  /** 调用开始时间戳(Date.now),仅 call 时有值,用于实时显示运行中工具的耗时。
   * result 时由 useChat 计算出 duration 后回填,前端可读 a.startedAt 和
   * Date.now() 差值渲染。*/
  startedAt?: number;
  /** 工具执行耗时(毫秒),result 时由 useChat 填入。 */
  durationMs?: number;
  /** 工具失败时的简短原因，保留给时间线诊断。 */
  summary?: string;
}

export type { TurnCommand, TurnSummary } from "@dtcloud/shared-ui/types/turn";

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
  | "settings"
  | "sessions";
