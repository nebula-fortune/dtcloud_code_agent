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

export interface ProviderConfig {
  name: string;
  kind: string;
  baseUrl: string;
  apiKey: string;
  /** 环境变量名（如 DEEPSEEK_API_KEY），由后端返回，用于 UI 提示"已从环境变量识别" */
  apiKeyEnv?: string;
  /** 后端实际能否解析到 key（明文 or 环境变量非空），让前端区分"未配置/已就绪" */
  apiKeyResolved?: boolean;
  model: string;
  models: string[];
  /** 上下文窗口大小（token 数），0/undefined = 未知。影响自动压缩历史阈值 */
  contextWindow?: number;
  /** 思考程度："" / "low" / "high" / "max"，仅对推理模型生效 */
  thinking?: string;
}

export interface ModelConfig {
  defaultModel: string;
  activeModel: string;
  providers: ProviderConfig[];
}
