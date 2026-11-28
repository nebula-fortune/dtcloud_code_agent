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
  | "dtframe"
  | "mcp"
  | "spec"
  | "remote"
  | "resources"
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

/**
 * Tauri chat-event 线上事件（{event_type, data}）。event_type 取自 canonical
 * union 的字面量提取（生成镜像单一来源，见 shared-ui types/chat 与
 * docs/REMAINING_TECH_DEBT.md §11），Rust 侧新增变体时此处自动跟进。
 */
export interface ChatEvent {
  event_type: import("@dtcloud/shared-ui/types/chat").ChatStreamEvent["type"];
  data: string;
}

// 模型配置类型已下沉 shared-ui（desktop/webui 共用），此处 re-export 保持既有导入路径兼容。
export type { ProviderConfig, ModelConfig } from "@dtcloud/shared-ui/components/settings/modelSettings";
