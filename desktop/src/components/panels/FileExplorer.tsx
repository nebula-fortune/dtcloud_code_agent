import { useState, useEffect } from "react";
import {
  tauriListDirectory,
  tauriReadFile,
  tauriWriteFile,
  tauriDeleteFile,
  tauriRenameFile,
  tauriGetProjectPath,
} from "../../lib/tauri";
import { open } from "@tauri-apps/plugin-dialog";
import { Icon } from "../common/Icons";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import { getFileIcon } from "../../lib/utils";
import type { FileNode } from "../../types";

interface FileExplorerProps {
  onFileOpen: (path: string, name: string, content: string) => void;
}

// 单目录渲染上限：超出时仅展示前 N 项并提示，避免大目录卡顿
const MAX_DIR_CHILDREN = 200;

export function FileExplorer({ onFileOpen }: FileExplorerProps) {
  const [, setRootPath] = useState("");
  const [tree, setTree] = useState<FileNode[]>([]);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(true);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; path: string; isDir: boolean } | null>(null);

  const loadDir = async (path: string) => {
    try {
      const nodes = await tauriListDirectory(path);
      return nodes;
    } catch {
      return [];
    }
  };

  const openProject = async () => {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") {
      setRootPath(selected);
      const nodes = await loadDir(selected);
      setTree(nodes);
      setExpanded(new Set([selected]));
    }
  };

  useEffect(() => {
    tauriGetProjectPath()
      .then(async (p) => {
        if (p) {
          setRootPath(p);
          const nodes = await loadDir(p);
          setTree(nodes);
          setExpanded(new Set([p]));
        }
      })
      .catch(() => {})
      .finally(() => setLoading(false));
  }, []);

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
      } catch {}
    }
  };

  const toggleDir = async (node: FileNode) => {
    if (!node.is_dir) return;
    if (!expanded.has(node.path)) {
      const children = await loadDir(node.path);
      node.children = children;
    }
    handleFileClick(node);
  };

  const handleContextMenu = (e: React.MouseEvent, node: FileNode) => {
    e.preventDefault();
    e.stopPropagation();
    setContextMenu({ x: e.clientX, y: e.clientY, path: node.path, isDir: node.is_dir });
  };

  useEffect(() => {
    const close = () => setContextMenu(null);
    window.addEventListener("click", close);
    return () => window.removeEventListener("click", close);
  }, []);

  const renderNode = (node: FileNode, depth: number): React.ReactNode => {
    const isExpanded = expanded.has(node.path);
    return (
      <div key={node.path}>
        <div
          onClick={() => toggleDir(node)}
          onContextMenu={(e) => handleContextMenu(e, node)}
          className="flex items-center gap-1 px-2 py-1 text-sm cursor-pointer hover:bg-surface-2 rounded truncate"
          style={{ paddingLeft: `${depth * 12 + 8}px` }}
        >
          {node.is_dir ? (
            <>
              <Icon name={isExpanded ? "chevronDown" : "chevronRight"} size={14} className="text-muted shrink-0" />
              <Icon name="folder" size={16} className="text-primary shrink-0" />
            </>
          ) : (
            <>
              <span className="w-3.5 shrink-0" />
              <span className="shrink-0">{getFileIcon(node.name, false)}</span>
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
                  （目录条目过多，仅显示前 {MAX_DIR_CHILDREN} 项）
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
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">文件</span>
        <button
          onClick={openProject}
          className="text-xs text-muted hover:text-content"
          title="打开项目"
          aria-label="打开项目"
        >
          <Icon name="folder" size={16} />
        </button>
      </div>
      <div className="flex-1 overflow-y-auto py-1">
        {loading ? (
          <LoadingSkeleton />
        ) : tree.length > 0 ? (
          tree
            .sort((a, b) => (a.is_dir === b.is_dir ? a.name.localeCompare(b.name) : a.is_dir ? -1 : 1))
            .map((node) => renderNode(node, 0))
        ) : (
          <div className="px-3 py-4 text-center text-xs text-muted">
            <button onClick={openProject} className="hover:text-content">
              点击打开项目
            </button>
          </div>
        )}
      </div>

      {/* Context menu */}
      {contextMenu && (
        <div
          className="fixed bg-surface border border-border rounded shadow-md py-1 z-50 text-sm"
          style={{ left: contextMenu.x, top: contextMenu.y }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            onClick={async () => {
              const name = prompt("文件名:");
              if (name) {
                await tauriWriteFile(`${contextMenu.path}/${name}`, "");
              }
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            新建文件
          </button>
          <button
            onClick={async () => {
              const name = prompt("目录名:");
              if (name) {
                await tauriWriteFile(`${contextMenu.path}/${name}/.gitkeep`, "");
              }
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            新建目录
          </button>
          <button
            onClick={async () => {
              const newName = prompt("新名称:", contextMenu.path.split("/").pop());
              if (newName) {
                const parent = contextMenu.path.split("/").slice(0, -1).join("/");
                await tauriRenameFile(contextMenu.path, `${parent}/${newName}`);
              }
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2 text-content-2"
          >
            重命名
          </button>
          <button
            onClick={async () => {
              await tauriDeleteFile(contextMenu.path);
              setContextMenu(null);
            }}
            className="block w-full text-left px-4 py-1.5 hover:bg-surface-2"
            style={{ color: "var(--color-danger)" }}
          >
            删除
          </button>
        </div>
      )}
    </div>
  );
}
