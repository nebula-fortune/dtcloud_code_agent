// Git 面板跨端数据契约：desktop 经 Tauri 命令、webui 经 HTTP 端点返回，
// 两端 JSON 字段（snake_case）必须与本文件一一对应。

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
