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
  startedAt?: number;
  durationMs?: number;
  summary?: string;
}

export type { TurnCommand, TurnSummary } from "@dtcloud/shared-ui/types/turn";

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

export interface GitInfo {
  branch: string;
  commits: Array<{ hash: string; message: string; author: string; date: string }>;
}

export interface GitFile {
  path: string;
  status: string;
  additions: number;
  deletions: number;
  staged: boolean;
  has_unstaged: boolean;
  untracked: boolean;
}

export interface GitDiscardResult {
  restored: string[];
  deleted_untracked: string[];
}

export interface GitStatus {
  files: GitFile[];
  current_diff: string;
}

// 与 src-tauri global_search.rs 的 SearchResult 字段一一对应。
export interface SearchResult {
  file: string;
  line: number;
  column: number;
  text: string;
  before: string;
  after: string;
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
