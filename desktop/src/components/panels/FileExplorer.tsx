import { useState, useEffect, useLayoutEffect, useRef, lazy, Suspense } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriListDirectory,
  tauriReadFile,
  tauriWriteFile,
  tauriDeleteFile,
  tauriRenameFile,
  tauriGetProjectPath,
  tauriSetProjectPath,
} from "../../lib/tauri";
import { open } from "@tauri-apps/plugin-dialog";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { joinPath, pathBasename, pathDirname } from "../../lib/path";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import { useToast } from "../common/useToast";
import { useConfirm } from "../common/useConfirm";
import { getFileIcon, formatError } from "../../lib/utils";
import { PanelHeader } from "./PanelPrimitives";
import type { FileNode } from "../../types";

// 对话框（Modal/OverlayFrame 代码）按需加载：FileExplorer 是默认侧栏面板、
// 在 entry chunk 里，静态引入会把 shared Modal 一并拖进入口。
const TextInputDialog = lazy(() => import("../common/TextInputDialog").then(m => ({ default: m.TextInputDialog })));
const ConfirmDialog = lazy(() => import("../common/ConfirmDialog").then(m => ({ default: m.ConfirmDialog })));

interface FileExplorerProps {
  onFileOpen: (path: string, name: string, content: string) => void;
  onFileIntent?: () => void;
  onProjectChange?: (path: string) => void;
}

// 单目录渲染上限：超出时仅展示前 N 项并提示，避免大目录卡顿
const MAX_DIR_CHILDREN = 200;

/**
 * 清洗用户输入的文件/目录名：trim、拒绝非法字符、拒绝路径穿越。
 * 返回 null 表示输入无效（调用方应跳过操作并提示）。
 */
function sanitizeFileName(raw: string): string | null {
  const name = raw.trim();
  if (!name) return null;
  // 拒绝 Windows/Linux 通用非法字符 + 路径分隔符（不允许在名字里嵌套路径）
  if (/[\\/:*?"<>|]/.test(name)) return null;
  // 拒绝路径穿越（不允许 . 或 .. 作为名字，或以 . 开头拼出 ../）
  if (name === "." || name === "..") return null;
  if (name.includes("/") || name.includes("\\")) return null;
  // 长度限制
  if (name.length > 255) return null;
  return name;
}

export function FileExplorer({ onFileOpen, onFileIntent, onProjectChange }: FileExplorerProps) {
  const { t } = useTranslation();
  const [rootPath, setRootPath] = useState("");
  const [tree, setTree] = useState<FileNode[]>([]);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(true);
  const [loadingPaths, setLoadingPaths] = useState<Set<string>>(new Set());
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; path: string; isDir: boolean } | null>(null);
  const [nameDialog, setNameDialog] = useState<{ kind: "file" | "directory" | "rename"; path: string; isDir: boolean } | null>(null);
  const [focusedPath, setFocusedPath] = useState("");
  const treeRef = useRef<HTMLDivElement>(null);
  const contextTriggerRef = useRef<HTMLElement | null>(null);
  const contextMenuRef = useRef<HTMLDivElement>(null);
  const { toast } = useToast();
  const { confirm: confirmDelete, state: confirmState, handleResult } = useConfirm();

  // nameDialog 的触发源有两处：树节点右键菜单、头部「新建文件」按钮（作用于根目录）
  const openNameDialogFor = (kind: "file" | "directory" | "rename", path: string, isDir: boolean) => {
    setNameDialog({ kind, path, isDir });
    setContextMenu(null);
  };

  const openNameDialog = (kind: "file" | "directory" | "rename") => {
    if (!contextMenu) return;
    openNameDialogFor(kind, contextMenu.path, contextMenu.isDir);
  };

  const submitNameDialog = async (rawName: string) => {
    if (!nameDialog) return;
    const name = sanitizeFileName(rawName);
    if (!name) return;
    try {
      if (nameDialog.kind === "rename") {
        const parent = pathDirname(nameDialog.path);
        await tauriRenameFile(nameDialog.path, joinPath(parent, name));
        await refreshDirectory(parent);
        toast(t("error.renamed"), "success");
      } else {
        const base = nameDialog.isDir ? nameDialog.path : pathDirname(nameDialog.path);
        const target = joinPath(base, name);
        await tauriWriteFile(nameDialog.kind === "directory" ? joinPath(target, ".gitkeep") : target, "");
        await refreshDirectory(base);
        toast(t(nameDialog.kind === "directory" ? "error.dirCreated" : "error.fileCreated"), "success");
      }
      setNameDialog(null);
    } catch {
      toast(t(nameDialog.kind === "rename" ? "error.renameFailed" : nameDialog.kind === "directory" ? "error.createDirFailed" : "error.createFileFailed"), "error");
    }
  };

  const loadDir = async (path: string) => {
    return tauriListDirectory(path);
  };

  const refreshDirectory = async (path: string) => {
    const nodes = await loadDir(path);
    if (path === rootPath) {
      setTree(nodes);
      return;
    }
    const replaceChildren = (items: FileNode[]): FileNode[] => items.map((item) =>
      item.path === path
        ? { ...item, children: nodes }
        : item.children ? { ...item, children: replaceChildren(item.children) } : item
    );
    setTree((prev) => replaceChildren(prev));
  };

  const openProject = async () => {
    try {
      const selected = await open({ directory: true, multiple: false });
      if (typeof selected === "string") {
        // 先让后端切换进程工作目录（agent 沙箱/工具调用随之下一条消息起
        // 锚定到新项目），成功后再更新资源管理器的根
        const root = await tauriSetProjectPath(selected);
        const nodes = await loadDir(root);
        setRootPath(root);
        setTree(nodes);
        setExpanded(new Set([root]));
        onProjectChange?.(root);
        toast(t("explorer.projectSwitched", { path: root }), "success");
      }
    } catch {
      toast(t("error.openProjectFailed"), "error");
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载根目录。
  // 同根刷新时保留已展开目录已加载的子节点，避免每次聚焦都折叠整棵树；
  // 根路径变化（打开新项目）时整棵树重建。
  const loadRoot = async () => {
    try {
      const p = await tauriGetProjectPath();
      if (!p) return;
      const nodes = await loadDir(p);
      if (p !== rootPath) {
        setRootPath(p);
        setTree(nodes);
        setExpanded(new Set([p]));
        return;
      }
      setTree((prev) => {
        const prevByPath = new Map(prev.map((node) => [node.path, node]));
        return nodes.map((node) => {
          const old = prevByPath.get(node.path);
          return old && expanded.has(node.path) && old.children ? { ...node, children: old.children } : node;
        });
      });
    } catch {
      // 刷新失败保持现有树，不打扰用户
    } finally {
      setLoading(false);
    }
  };
  usePanelRefresh(loadRoot);

  useEffect(() => {
    const items = Array.from(treeRef.current?.querySelectorAll<HTMLElement>('[role="treeitem"]') ?? []);
    if (items.length === 0 || items.some((item) => item.dataset.treePath === focusedPath)) return;
    setFocusedPath(items[0]?.dataset.treePath ?? "");
  }, [expanded, focusedPath, tree]);

  const handleFileClick = async (node: FileNode) => {
    if (node.is_dir) {
      setExpanded((prev) => {
        const next = new Set(prev);
        if (next.has(node.path)) next.delete(node.path);
        else next.add(node.path);
        return next;
      });
    } else {
      try {
        const content = await tauriReadFile(node.path);
        onFileOpen(node.path, node.name, content);
      } catch (e) {
        // 后端会返回具体原因（如文件过大 / 二进制内容），直接展示给用户
        toast(formatError(e, t("error.openFileFailed", { name: node.name })), "error");
      }
    }
  };

  const toggleDir = async (node: FileNode) => {
    if (!node.is_dir) return;
    if (expanded.has(node.path)) {
      setExpanded((prev) => {
        const next = new Set(prev);
        next.delete(node.path);
        return next;
      });
      return;
    }
    if (!node.children) {
      setLoadingPaths((prev) => new Set(prev).add(node.path));
      try {
        const children = await tauriListDirectory(node.path);
        const updateChildren = (nodes: FileNode[]): FileNode[] => nodes.map((item) =>
          item.path === node.path
            ? { ...item, children }
            : item.children ? { ...item, children: updateChildren(item.children) } : item
        );
        setTree((prev) => updateChildren(prev));
      } catch {
        toast(t("error.readDirFailed", { name: node.name }), "error");
        return;
      } finally {
        setLoadingPaths((prev) => {
          const next = new Set(prev);
          next.delete(node.path);
          return next;
        });
      }
    }
    setExpanded((prev) => new Set(prev).add(node.path));
  };

  const handleContextMenu = (e: React.MouseEvent, node: FileNode) => {
    e.preventDefault();
    e.stopPropagation();
    contextTriggerRef.current = e.currentTarget as HTMLElement;
    setContextMenu({ x: e.clientX, y: e.clientY, path: node.path, isDir: node.is_dir });
  };

  useEffect(() => {
    if (!contextMenu) return undefined;
    const close = () => setContextMenu(null);
    // 右键菜单关闭：点击任意位置 + Esc + 滚动/缩放（避免菜单漂离触发位置）
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        close();
        contextTriggerRef.current?.focus();
      }
    };
    window.addEventListener("click", close);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [contextMenu]);

  useLayoutEffect(() => {
    if (!contextMenu || !contextMenuRef.current) return;
    const margin = 4;
    const rect = contextMenuRef.current.getBoundingClientRect();
    const x = Math.max(margin, Math.min(contextMenu.x, window.innerWidth - rect.width - margin));
    const y = Math.max(margin, Math.min(contextMenu.y, window.innerHeight - rect.height - margin));
    if (x === contextMenu.x && y === contextMenu.y) return;
    setContextMenu((current) => current ? { ...current, x, y } : current);
  }, [contextMenu]);

  const renderNode = (node: FileNode, depth: number): React.ReactNode => {
    const isExpanded = expanded.has(node.path);
    return (
      <div key={node.path}>
        <div
          onClick={() => node.is_dir ? toggleDir(node) : handleFileClick(node)}
          onPointerDown={() => {
            if (!node.is_dir) onFileIntent?.();
          }}
          onKeyDown={(event) => {
            if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
              event.preventDefault();
              const rect = event.currentTarget.getBoundingClientRect();
              contextTriggerRef.current = event.currentTarget;
              setContextMenu({ x: rect.left + 16, y: rect.bottom, path: node.path, isDir: node.is_dir });
              return;
            }
            if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") {
              const items = treeRef.current?.querySelectorAll<HTMLElement>('[role="treeitem"]');
              if (!items?.length) return;
              const currentIndex = Array.from(items).indexOf(event.currentTarget);
              if (currentIndex < 0) return;
              const nextIndex = event.key === "ArrowDown"
                ? Math.min(currentIndex + 1, items.length - 1)
                : event.key === "ArrowUp"
                  ? Math.max(currentIndex - 1, 0)
                  : event.key === "Home"
                    ? 0
                    : items.length - 1;
              const nextItem = items.item(nextIndex);
              if (!nextItem) return;
              event.preventDefault();
              nextItem.focus();
              return;
            }
            if (event.key === "ArrowRight" && node.is_dir && !isExpanded) {
              event.preventDefault();
              void toggleDir(node);
              return;
            }
            if (event.key === "ArrowRight" && node.is_dir && isExpanded) {
              const items = treeRef.current?.querySelectorAll<HTMLElement>('[role="treeitem"]');
              if (!items) return;
              const currentIndex = Array.from(items).indexOf(event.currentTarget);
              if (currentIndex < 0) return;
              const firstChild = items.item(currentIndex + 1);
              if (firstChild?.getAttribute("aria-level") === String(depth + 2)) {
                event.preventDefault();
                firstChild.focus();
              }
              return;
            }
            if (event.key === "ArrowLeft" && node.is_dir && isExpanded) {
              event.preventDefault();
              void toggleDir(node);
              return;
            }
            if (event.key === "ArrowLeft") {
              const items = treeRef.current?.querySelectorAll<HTMLElement>('[role="treeitem"]');
              if (!items) return;
              const currentIndex = Array.from(items).indexOf(event.currentTarget);
              if (currentIndex < 0) return;
              event.preventDefault();
              for (let index = currentIndex - 1; index >= 0; index -= 1) {
                const candidate = items.item(index);
                if (candidate?.getAttribute("aria-level") === String(depth)) {
                  candidate.focus();
                  break;
                }
              }
              return;
            }
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            if (node.is_dir) void toggleDir(node);
            else void handleFileClick(node);
          }}
          onContextMenu={(e) => handleContextMenu(e, node)}
          onFocus={() => setFocusedPath(node.path)}
          role="treeitem"
          tabIndex={focusedPath === node.path ? 0 : -1}
          data-tree-path={node.path}
          aria-level={depth + 1}
          aria-expanded={node.is_dir ? isExpanded : undefined}
          className="flex items-center gap-1 px-2 py-1 text-sm cursor-pointer hover:bg-surface-2 rounded truncate"
          style={{ paddingLeft: `${depth * 12 + 8}px` }}
        >
          {node.is_dir ? (
            <>
              {loadingPaths.has(node.path) ? (
                <span className="w-3.5 h-3.5 border-2 border-primary border-t-transparent rounded-full animate-spin shrink-0" />
              ) : (
                <Icon name={isExpanded ? "chevronDown" : "chevronRight"} size={14} className="text-muted shrink-0" />
              )}
              <Icon name="folder" size={16} className="text-primary shrink-0" />
            </>
          ) : (
            <>
              <span className="w-3.5 shrink-0" />
              <Icon name={getFileIcon(node.name, false)} size={16} className="text-muted shrink-0" />
            </>
          )}
          <span className="truncate text-content-2">{node.name}</span>
        </div>
        {node.is_dir && isExpanded && node.children && (() => {
          const sorted = [...node.children].sort((a, b) =>
            a.is_dir === b.is_dir ? a.name.localeCompare(b.name) : a.is_dir ? -1 : 1
          );
          const visibleChildren = sorted.slice(0, MAX_DIR_CHILDREN);
          const truncated = sorted.length > MAX_DIR_CHILDREN;
          return (
            <div>
              {visibleChildren.map((child) => renderNode(child, depth + 1))}
              {truncated && (
                <div
                  className="px-2 py-1 text-xs text-muted italic"
                  style={{ paddingLeft: `${(depth + 1) * 12 + 8}px` }}
                >
                  {t("explorer.tooMany", { count: MAX_DIR_CHILDREN })}
                </div>
              )}
            </div>
          );
        })()}
      </div>
    );
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader
        icon="files"
        title={t("explorer.title")}
        action={
          <div className="flex items-center gap-1">
            <Tooltip content={t("explorer.newFile")}>
              <button
                onClick={() => { if (rootPath) openNameDialogFor("file", rootPath, true); }}
                disabled={!rootPath}
                aria-label={t("explorer.newFile")}
                className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content disabled:opacity-50"
              >
                <Icon name="file" size={15} />
              </button>
            </Tooltip>
            <Tooltip content={t("explorer.refresh")}>
              <button
                onClick={() => void loadRoot()}
                className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
                aria-label={t("explorer.refresh")}
              >
                <Icon name="refresh" size={15} />
              </button>
            </Tooltip>
            <Tooltip content={t("explorer.openProject")}>
              <button
                onClick={openProject}
                className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
                aria-label={t("explorer.openProject")}
              >
                <Icon name="folder" size={15} />
              </button>
            </Tooltip>
          </div>
        }
      />
      <div ref={treeRef} className="flex-1 overflow-y-auto py-1" role="tree" aria-label={t("explorer.title")}>
        {loading ? (
          <LoadingSkeleton />
        ) : tree.length > 0 ? (
          [...tree]
            .sort((a, b) => (a.is_dir === b.is_dir ? a.name.localeCompare(b.name) : a.is_dir ? -1 : 1))
            .map((node) => renderNode(node, 0))
        ) : (
          <div className="px-3 py-4 text-center text-xs text-muted">
            <button onClick={openProject} className="hover:text-content">
              {t("explorer.empty")}
            </button>
          </div>
        )}
      </div>

      {/* Context menu */}
      {contextMenu && (
        <div
          ref={contextMenuRef}
          className="fixed bg-surface border border-border rounded shadow-md py-1 z-50 text-sm"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(event) => {
            if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
            const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]'));
            if (items.length === 0) return;
            const currentIndex = items.indexOf(document.activeElement as HTMLElement);
            const nextIndex = event.key === "Home"
              ? 0
              : event.key === "End"
                ? items.length - 1
                : event.key === "ArrowDown"
                  ? (currentIndex + 1) % items.length
                  : (currentIndex - 1 + items.length) % items.length;
            event.preventDefault();
            items[nextIndex]?.focus();
          }}
          role="menu"
          aria-label={t("explorer.contextMenu")}
        >
          <button
            autoFocus
            role="menuitem"
            onClick={() => openNameDialog("file")}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            {t("explorer.newFile")}
          </button>
          <button
            role="menuitem"
            onClick={() => openNameDialog("directory")}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            {t("explorer.newDir")}
          </button>
          <button
            role="menuitem"
            onClick={() => openNameDialog("rename")}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            {t("common.rename")}
          </button>
          <button
            role="menuitem"
            onClick={async () => {
              const targetName = pathBasename(contextMenu.path);
              setContextMenu(null);
              const ok = await confirmDelete({
                message: t("error.deleteConfirm", { name: targetName }),
                danger: true,
              });
              if (!ok) return;
              try {
                await tauriDeleteFile(contextMenu.path);
                await refreshDirectory(pathDirname(contextMenu.path));
                toast(t("error.deleted"), "success");
              } catch { toast(t("error.deleteFailed"), "error"); }
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2"
            style={{ color: "var(--color-danger)" }}
          >
            {t("common.delete")}
          </button>
        </div>
      )}
      {nameDialog && (
        <Suspense fallback={null}>
          <TextInputDialog
            title={t(nameDialog.kind === "file" ? "explorer.newFile" : nameDialog.kind === "directory" ? "explorer.newDir" : "common.rename")}
            label={t("explorer.nameLabel")}
            initialValue={nameDialog.kind === "rename" ? pathBasename(nameDialog.path) : ""}
            submitLabel={t(nameDialog.kind === "rename" ? "common.rename" : "common.create")}
            validate={(value) => sanitizeFileName(value) ? null : t("explorer.invalidName")}
            onSubmit={submitNameDialog}
            onCancel={() => setNameDialog(null)}
          />
        </Suspense>
      )}
      {confirmState.open && (
        <Suspense fallback={null}>
          <ConfirmDialog state={confirmState} onResult={handleResult} />
        </Suspense>
      )}
    </div>
  );
}
