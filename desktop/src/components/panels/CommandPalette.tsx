import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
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
  { id: "save", labelKey: "commandPalette.save", icon: "save" as const },
  { id: "search", labelKey: "commandPalette.globalSearch", icon: "search" as const },
  { id: "terminal", labelKey: "commandPalette.openTerminal", icon: "terminal" as const },
  { id: "git", labelKey: "commandPalette.gitPanel", icon: "git" as const },
] as const;

export function CommandPalette({ open, mode, onClose, onFileSelect, onCommand }: CommandPaletteProps) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [files, setFiles] = useState<FileNode[]>([]);
  const [loadingFiles, setLoadingFiles] = useState(false);
  const [fileSearchError, setFileSearchError] = useState(false);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  const resultsRef = useRef<HTMLDivElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  // 项目根路径缓存：每次打开面板时重置（「打开项目」可能已切换根），一次打开周期内只取一次
  const projectPathRef = useRef<string | null>(null);
  // 搜索序号：丢弃过期的响应（旧 query 的结果晚到时不能覆盖新结果）
  const searchSeq = useRef(0);

  useEffect(() => {
    if (open) {
      previousFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      setQuery("");
      setSelectedIdx(0);
      setFileSearchError(false);
      // 项目根可能已被资源管理器的「打开项目」切换，每次打开面板重新取
      projectPathRef.current = null;
      const focusTimer = window.setTimeout(() => inputRef.current?.focus(), 10);
      return () => window.clearTimeout(focusTimer);
    }
    const previousFocus = previousFocusRef.current;
    if (previousFocus?.isConnected) previousFocus.focus();
    previousFocusRef.current = null;
    return undefined;
  }, [open]);

  // 文件模式下把 query 传给后端搜索（防抖 200ms）。
  // 旧实现只在打开时取后端 BFS 前 100 个文件然后纯客户端过滤，
  // 大项目里大多数文件根本搜不到；search_files 本身支持按 query 服务端过滤。
  useEffect(() => {
    if (!open || mode !== "file") return undefined;
    setLoadingFiles(true);
    setFileSearchError(false);
    const seq = ++searchSeq.current;
    const timer = window.setTimeout(() => {
      const run = (root: string) => {
        tauriSearchFiles(root, query)
          .then((res) => {
            if (seq === searchSeq.current) setFiles(res);
          })
          .catch(() => {
            if (seq === searchSeq.current) {
              setFiles([]);
              setFileSearchError(true);
            }
          })
          .finally(() => {
            if (seq === searchSeq.current) setLoadingFiles(false);
          });
      };
      if (projectPathRef.current != null) {
        run(projectPathRef.current);
      } else {
        tauriGetProjectPath()
          .then((p) => {
            projectPathRef.current = p;
            run(p);
          })
          .catch(() => {
            if (seq === searchSeq.current) {
              setFiles([]);
              setFileSearchError(true);
              setLoadingFiles(false);
            }
          });
      }
    }, 200);
    return () => window.clearTimeout(timer);
  }, [open, mode, query]);

  // 后端已按 query 过滤，这里只截断展示数量
  const filteredFiles = files.slice(0, 30);

  const filteredCommands = query
    ? COMMANDS.filter((c) => t(c.labelKey).toLowerCase().includes(query.toLowerCase()))
    : COMMANDS;

  const items = mode === "file" ? filteredFiles : filteredCommands;
  const maxIdx = items.length - 1;

  const handleDialogKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab") return;
    const focusable = Array.from(
      dialogRef.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
      ) ?? [],
    );
    if (focusable.length < 2) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  useEffect(() => {
    setSelectedIdx((idx) => Math.min(Math.max(idx, 0), Math.max(maxIdx, 0)));
  }, [maxIdx]);

  useEffect(() => {
    if (!open || items.length === 0) return;
    resultsRef.current
      ?.querySelector<HTMLElement>(`#palette-item-${selectedIdx}`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [items.length, mode, open, query, selectedIdx]);

  if (!open) return null;

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelectedIdx((p) => Math.min(p + 1, maxIdx));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIdx((p) => Math.max(p - 1, 0));
    } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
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
        ref={dialogRef}
        className="w-full max-w-lg bg-surface border border-border rounded shadow-md overflow-hidden"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleDialogKeyDown}
        role="dialog"
        aria-modal="true"
        aria-label={mode === "file" ? t("commandPalette.jumpToFile") : t("commandPalette.commandPalette")}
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
            role="combobox"
            aria-controls="command-palette-results"
            aria-expanded={items.length > 0}
            aria-activedescendant={items[selectedIdx] ? `palette-item-${selectedIdx}` : undefined}
            placeholder={mode === "file" ? t("commandPalette.filePlaceholder") : t("commandPalette.commandPlaceholder")}
            aria-label={mode === "file" ? t("commandPalette.searchFile") : t("commandPalette.searchCommand")}
            className="flex-1 bg-transparent text-sm text-content outline-none"
          />
        </div>
        <div ref={resultsRef} id="command-palette-results" role="listbox" className="max-h-80 overflow-y-auto py-1">
          {loadingFiles && mode === "file" ? (
            <p className="px-4 py-4 text-center text-xs text-muted">{t("commandPalette.loadingFiles")}</p>
          ) : mode === "file"
            ? filteredFiles.map((file, i) => (
                <button
                  key={file.path}
                  type="button"
                  id={`palette-item-${i}`}
                  role="option"
                  aria-selected={i === selectedIdx}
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
                  role="option"
                  aria-selected={i === selectedIdx}
                  onClick={() => {
                    onCommand?.(cmd.id);
                    onClose();
                  }}
                  className={`flex w-full items-center gap-2 px-4 py-2 text-sm text-left cursor-pointer ${
                    i === selectedIdx ? "bg-surface-3" : "hover:bg-surface-2"
                  }`}
                >
                  <Icon name={cmd.icon} size={16} className="text-muted" />
                  {t(cmd.labelKey)}
                </button>
              ))}
          {!loadingFiles && fileSearchError && mode === "file" && (
            <p className="px-4 py-4 text-center text-xs text-danger" role="alert">
              {t("commandPalette.searchFailed")}
            </p>
          )}
          {!loadingFiles && !fileSearchError && items.length === 0 && (
            <p className="px-4 py-4 text-center text-xs text-muted">{t("commandPalette.noMatch")}</p>
          )}
        </div>
      </div>
    </div>
  );
}
