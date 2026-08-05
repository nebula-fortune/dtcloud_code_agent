import { useState, useEffect, useRef } from "react";
import { tauriSearchFiles, tauriGetProjectPath } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import type { FileNode } from "../../types";

interface CommandPaletteProps {
  open: boolean;
  mode: "file" | "command";
  onClose: () => void;
  onFileSelect: (path: string) => void;
  onCommand?: (cmd: AppCommand) => void;
}

export type AppCommand = "save" | "search" | "terminal" | "git";

const COMMANDS = [
  { id: "save", label: "保存文件", icon: "save" as const },
  { id: "search", label: "全局搜索", icon: "search" as const },
  { id: "terminal", label: "打开终端", icon: "terminal" as const },
  { id: "git", label: "Git 面板", icon: "git" as const },
] as const;

export function CommandPalette({ open, mode, onClose, onFileSelect, onCommand }: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [files, setFiles] = useState<FileNode[]>([]);
  const [loadingFiles, setLoadingFiles] = useState(false);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelectedIdx(0);
      const focusTimer = window.setTimeout(() => inputRef.current?.focus(), 10);
      if (mode === "file") {
        setLoadingFiles(true);
        tauriGetProjectPath().then((p) => {
          tauriSearchFiles(p, "").then(setFiles).catch(() => {}).finally(() => setLoadingFiles(false));
        });
      }
      return () => window.clearTimeout(focusTimer);
    }
    return undefined;
  }, [open, mode]);

  const filteredFiles = query
    ? files.filter((f) => f.path.toLowerCase().includes(query.toLowerCase())).slice(0, 30)
    : files.slice(0, 30);

  const filteredCommands = query
    ? COMMANDS.filter((c) => c.label.toLowerCase().includes(query.toLowerCase()))
    : COMMANDS;

  const items = mode === "file" ? filteredFiles : filteredCommands;
  const maxIdx = items.length - 1;

  useEffect(() => {
    setSelectedIdx((idx) => Math.min(Math.max(idx, 0), Math.max(maxIdx, 0)));
  }, [maxIdx]);

  if (!open) return null;

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelectedIdx((p) => Math.min(p + 1, maxIdx));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIdx((p) => Math.max(p - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (mode === "file" && filteredFiles[selectedIdx]) {
        onFileSelect(filteredFiles[selectedIdx].path);
        onClose();
      } else if (mode === "command" && filteredCommands[selectedIdx]) {
        onCommand?.(filteredCommands[selectedIdx].id);
        onClose();
      }
    } else if (e.key === "Escape") {
      onClose();
    }
  };

  return (
    <div
      className="fixed inset-0 flex items-start justify-center pt-20 z-50 bg-black/20"
      onClick={onClose}
      role="presentation"
    >
      <div
        className="w-full max-w-lg bg-surface border border-border rounded shadow-md overflow-hidden"
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={mode === "file" ? "跳转到文件" : "命令面板"}
      >
        <div className="flex items-center gap-2 px-4 py-3 border-b border-border">
          <Icon name={mode === "file" ? "file" : "settings"} size={18} className="text-muted" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIdx(0);
            }}
            onKeyDown={handleKeyDown}
            aria-activedescendant={items[selectedIdx] ? `palette-item-${selectedIdx}` : undefined}
            placeholder={mode === "file" ? "跳转到文件..." : "输入命令..."}
            aria-label={mode === "file" ? "搜索文件" : "搜索命令"}
            className="flex-1 bg-transparent text-sm text-content outline-none"
          />
        </div>
        <div className="max-h-80 overflow-y-auto py-1">
          {loadingFiles && mode === "file" ? (
            <p className="px-4 py-4 text-center text-xs text-muted">正在加载文件...</p>
          ) : mode === "file"
            ? filteredFiles.map((file, i) => (
                <button
                  key={file.path}
                  type="button"
                  id={`palette-item-${i}`}
                  onClick={() => {
                    onFileSelect(file.path);
                    onClose();
                  }}
                  className={`block w-full text-left px-4 py-2 text-sm cursor-pointer truncate ${
                    i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
                  }`}
                >
                  {file.path}
                </button>
              ))
            : filteredCommands.map((cmd, i) => (
                <button
                  key={cmd.id}
                  type="button"
                  id={`palette-item-${i}`}
                  onClick={() => {
                    onCommand?.(cmd.id);
                    onClose();
                  }}
                  className={`flex w-full items-center gap-2 px-4 py-2 text-sm text-left cursor-pointer ${
                    i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
                  }`}
                >
                  <Icon name={cmd.icon} size={16} className="text-muted" />
                  {cmd.label}
                </button>
              ))}
          {!loadingFiles && items.length === 0 && (
            <p className="px-4 py-4 text-center text-xs text-muted">无匹配项</p>
          )}
        </div>
      </div>
    </div>
  );
}
