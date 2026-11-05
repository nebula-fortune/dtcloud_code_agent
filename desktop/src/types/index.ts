export type { Message, ToolAnnotation } from "@dtcloud/shared-ui/types/chat";

export type { TurnCommand, TurnSummary } from "@dtcloud/shared-ui/types/turn";

export type {
  GitInfo,
  GitFile,
  GitDiscardResult,
  GitStatus,
} from "@dtcloud/shared-ui/types/git";

export type { SearchResult } from "@dtcloud/shared-ui/types/search";

export type { PanelStreamEvent } from "@dtcloud/shared-ui/types/review";

export type AppMode = "build" | "plan";

export interface PlanArtifact {
  content: string;
  workspaceFingerprint: string;
  createdAt: number;
  status: "ready" | "stale" | "applying" | "applied";
}

export type SidebarPanel =
  | "explorer"
  | "search"
  | "git"
  | "skills"
  | "rules"
  | "memories"
  | "dtcloud"
  | "mcp"
  | "spec"
  | "remote"
  | "settings";

export type BottomPanelTab =
  | "terminal"
  | "diff"
  | "review"
  | "solo"
  | "tasks"
  | "agent"
  | "browser"
  | "figma";

export interface FileNode {
  name: string;
  path: string;
  is_dir: boolean;
  children?: FileNode[];
}

export interface EditorTab {
  path: string;
  name: string;
  content: string;
  dirty: boolean;
  language: string;
}

export interface ChatEvent {
  event_type: "text" | "reasoning" | "tool_call" | "tool_result" | "turn_summary" | "done" | "error" | "failover" | "routed";
  data: string;
}

// 模型配置类型已下沉 shared-ui（desktop/webui 共用），此处 re-export 保持既有导入路径兼容。
export type { ProviderConfig, ModelConfig } from "@dtcloud/shared-ui/components/settings/modelSettings";
