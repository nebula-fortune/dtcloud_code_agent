import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriSearchFiles, tauriGetProjectPath } from "../../lib/tauri";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Modal } from "@dtcloud/shared-ui/components/overlay/Modal";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import type { FileNode } from "../../types";
import { pathBasename, pathDirname } from "../../lib/path";
import { PALETTE_COMMANDS, type AppCommand } from "../../lib/shortcuts";

// AppCommand 与命令列表数据源已迁移到 lib/shortcuts.ts（与全局快捷键同源），
// 这里保留 re-export 兼容既有调用方。
export type { AppCommand };

interface CommandPaletteProps {
  open: boolean;
  mode: "file" | "command";
  onClose: () => void;
  onFileSelect: (path: string) => void;
  onCommand?: (cmd: AppCommand) => void;
}

export function CommandPalette({ open, mode, onClose, onFileSelect, onCommand }: CommandPaletteProps) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [files, setFiles] = useState<FileNode[]>([]);
  const [loadingFiles, setLoadingFiles] = useState(false);
  const [fileSearchError, setFileSearchError] = useState(false);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const resultsRef = useRef<HTMLDivElement>(null);
  // 项目根路径缓存：每次打开面板时重置（「打开项目」可能已切换根），一次打开周期内只取一次
  const projectPathRef = useRef<string | null>(null);
  // 搜索序号：丢弃过期的响应（旧 query 的结果晚到时不能覆盖新结果）
  const searchSeq = useRef(0);

  // 遮罩/焦点陷阱/Esc/进出场动画统一走 shared Modal（position="top" 对齐
  // 命令面板的顶部 12vh 定位；max-w-xl 经 className 恢复旧宽度）。

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelectedIdx(0);
      setFileSearchError(false);
      // 项目根可能已被资源管理器的「打开项目」切换，每次打开面板重新取
      projectPathRef.current = null;
      const focusTimer = window.setTimeout(() => inputRef.current?.focus(), 10);
      return () => window.clearTimeout(focusTimer);
    }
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
    ? PALETTE_COMMANDS.filter((c) => t(c.labelKey).toLowerCase().includes(query.toLowerCase()))
    : PALETTE_COMMANDS;

  const items = mode === "file" ? filteredFiles : filteredCommands;
  const maxIdx = items.length - 1;

  useEffect(() => {
    setSelectedIdx((idx) => Math.min(Math.max(idx, 0), Math.max(maxIdx, 0)));
  }, [maxIdx]);

  useEffect(() => {
    if (!open || items.length === 0) return;
    resultsRef.current
      ?.querySelector<HTMLElement>(`#palette-item-${selectedIdx}`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [items.length, mode, open, query, selectedIdx]);

  // 可见性（含关闭退场动画）由 Modal 控制，这里不再按 open 提前 return。
  const handleKeyDown = (e: React.KeyboardEvent) => {
    // 空列表回绕取模会得 NaN，直接跳过（Enter 对空列表本就无事可做）。
    if (items.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      // 越界回绕（与 webui 命令面板/VS Code 一致；此前 clamp 到边界两端不一致）。
      setSelectedIdx((p) => (p + 1) % items.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIdx((p) => (p - 1 + items.length) % items.length);
    } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (mode === "file" && filteredFiles[selectedIdx]) {
        onFileSelect(filteredFiles[selectedIdx].path);
        onClose();
      } else if (mode === "command" && filteredCommands[selectedIdx]) {
        onCommand?.(filteredCommands[selectedIdx].id);
        onClose();
      }
    }
    // Escape 由 Modal 的焦点陷阱统一处理（任意焦点位置可关）。
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      label={mode === "file" ? t("commandPalette.jumpToFile") : t("commandPalette.commandPalette")}
      position="top"
      className="max-w-xl rounded-md border border-border-light bg-surface shadow-md"
    >
        <div className="flex h-12 items-center gap-3 border-b border-border px-3">
          <Icon name={mode === "file" ? "search" : "settings"} size={17} className="shrink-0 text-primary" />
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
            className="min-w-0 flex-1 bg-transparent text-sm text-content outline-none placeholder:text-muted"
          />
          {query && (
            <Tooltip content={t("commandPalette.clearSearch")}>
              <button
                type="button"
                onClick={() => {
                  setQuery("");
                  setSelectedIdx(0);
                  inputRef.current?.focus();
                }}
                className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
                aria-label={t("commandPalette.clearSearch")}
              >
                <Icon name="close" size={14} />
              </button>
            </Tooltip>
          )}
          <Tooltip content={t("common.close")}>
            <button
              type="button"
              onClick={onClose}
              className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
              aria-label={t("common.close")}
            >
              <Icon name="close" size={15} />
            </button>
          </Tooltip>
        </div>
        <div className="flex h-8 items-center border-b border-border bg-base px-3 text-xs font-medium uppercase text-muted">
          {t(mode === "file" ? "commandPalette.filesSection" : "commandPalette.commandsSection")}
        </div>
        <div ref={resultsRef} id="command-palette-results" role="listbox" className="max-h-80 min-h-14 overflow-y-auto py-1.5">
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
                  className={`relative flex h-11 w-full cursor-pointer items-center gap-3 px-3 text-left ${
                    i === selectedIdx ? "bg-primary-light text-content" : "text-content-2 hover:bg-surface-2"
                  }`}
                >
                  {i === selectedIdx && <span className="absolute inset-y-2 left-0 w-0.5 rounded-r bg-primary" />}
                  <Icon name="file" size={15} className={i === selectedIdx ? "shrink-0 text-primary" : "shrink-0 text-muted"} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm font-medium">{pathBasename(file.path)}</span>
                    <span className="mt-0.5 block truncate font-mono text-xs text-muted">{pathDirname(file.path)}</span>
                  </span>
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
                  className={`relative flex h-10 w-full cursor-pointer items-center gap-3 px-3 text-left text-sm ${
                    i === selectedIdx ? "bg-primary-light text-content" : "text-content-2 hover:bg-surface-2"
                  }`}
                >
                  {i === selectedIdx && <span className="absolute inset-y-2 left-0 w-0.5 rounded-r bg-primary" />}
                  <Icon name={cmd.icon} size={15} className={i === selectedIdx ? "text-primary" : "text-muted"} />
                  <span className="font-medium">{t(cmd.labelKey)}</span>
                  {cmd.shortcut && (
                    <kbd className="ml-auto rounded border border-border bg-surface-2 px-1.5 py-0.5 font-mono text-xs text-muted">{cmd.shortcut}</kbd>
                  )}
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
    </Modal>
  );
}
