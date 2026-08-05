export interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
}

export interface ToolAnnotation {
  label: string;
  type: "call" | "result";
  success?: boolean;
}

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
  | "dtcloud"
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
  event_type: "text" | "reasoning" | "tool_call" | "tool_result" | "done" | "error";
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
}

export interface GitStatus {
  files: GitFile[];
  current_diff: string;
}

export interface SearchResult {
  path: string;
  line: number;
  column: number;
  match: string;
  context: string;
}

export interface ProviderConfig {
  name: string;
  kind: string;
  baseUrl: string;
  apiKey: string;
  model: string;
  models: string[];
}

export interface ModelConfig {
  defaultModel: string;
  activeModel: string;
  providers: ProviderConfig[];
}
