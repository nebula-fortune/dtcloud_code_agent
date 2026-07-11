import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { FileNode, GitInfo, SearchResult, ChatEvent } from "../types";

// ── File Operations ──
export const tauriListDirectory = (path: string) =>
  invoke<FileNode[]>("list_directory", { path });

export const tauriReadFile = (path: string) =>
  invoke<string>("read_file", { path });

export const tauriWriteFile = (path: string, content: string) =>
  invoke<void>("write_file", { path, content });

export const tauriDeleteFile = (path: string) =>
  invoke<void>("delete_file", { path });

export const tauriRenameFile = (oldPath: string, newPath: string) =>
  invoke<void>("rename_file", { oldPath, newPath });

export const tauriSearchFiles = (rootPath: string, query: string) =>
  invoke<FileNode[]>("search_files", { rootPath, query });

export const tauriGetProjectPath = () =>
  invoke<string>("get_project_path");

// ── Chat ──
export const tauriChatSend = (message: string) =>
  invoke<void>("chat_send", { message });

export const tauriChatCancel = () =>
  invoke<void>("chat_cancel");

export const tauriChatHistory = () =>
  invoke<Array<{ role: string; content: string }>>("chat_history");

// ── Terminal ──
export const tauriTerminalCreate = (cwd?: string) =>
  invoke<number>("terminal_create", { cwd: cwd ?? null });

export const tauriTerminalWrite = (id: number, data: string) =>
  invoke<void>("terminal_write", { id, data });

export const tauriTerminalResize = (id: number, cols: number, rows: number) =>
  invoke<void>("terminal_resize", { id, cols, rows });

export const tauriTerminalKill = (id: number) =>
  invoke<void>("terminal_kill", { id });

// ── Git ──
export const tauriGitInfo = () =>
  invoke<GitInfo>("git_info");

export const tauriGitCommit = (message: string) =>
  invoke<void>("git_commit", { message });

// ── Code Completion ──
export const tauriCodeCompletion = (
  filePath: string, prefix: string, suffix: string, language: string
) =>
  invoke<string>("code_completion", { filePath, prefix, suffix, language });

// ── Global Search ──
export const tauriGlobalSearch = (
  rootPath: string, query: string, caseSensitive: boolean, regexMode: boolean
) =>
  invoke<SearchResult[]>("global_search", { rootPath, query, caseSensitive, regexMode });

// ── Event Listeners ──
export function onChatEvent(handler: (event: ChatEvent) => void): Promise<UnlistenFn> {
  return listen<ChatEvent>("chat-event", (e) => handler(e.payload));
}

export function onTerminalOutput(handler: (data: { id: number; data: string }) => void): Promise<UnlistenFn> {
  return listen<{ id: number; data: string }>("terminal-output", (e) => handler(e.payload));
}

// ── Window Controls ──
export const windowMinimize = () => getCurrentWindow().minimize();
export const windowToggleMaximize = () => getCurrentWindow().toggleMaximize();
export const windowClose = () => getCurrentWindow().close();
