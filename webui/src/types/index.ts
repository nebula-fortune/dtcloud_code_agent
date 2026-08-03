export interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
}

export interface ToolAnnotation {
  id: string;
  label: string;
  type: "call" | "result";
  success?: boolean;
}

export type StreamEvent =
  | { type: "text"; data: string }
  | { type: "reasoning"; data: string }
  | { type: "tool_call"; data: { name: string; id: string; arguments: string } }
  | {
      type: "tool_result";
      data: { name: string; id: string; result: string; success: boolean };
    }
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

export type BottomPanelTab =
  | "terminal"
  | "diff"
  | "review"
  | "solo"
  | "tasks"
  | "agent"
  | "browser"
  | "figma";
