import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { PanelEmptyState, PanelHeader } from "@dtcloud/shared-ui/components/panels/PanelPrimitives";
import { LoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import { usePanelRefresh } from "@dtcloud/shared-ui/hooks/usePanelRefresh";
import { fetchProjectFiles, type FileEntry } from "../../lib/sidebarApi";

interface FileRowsProps {
  entries: FileEntry[];
  depth?: number;
  expanded: Set<string>;
  children: Record<string, FileEntry[]>;
  childrenError: ReadonlySet<string>;
  loadingPath: string | null;
  onToggle: (path: string) => void;
  onRetry: (path: string) => void;
  onInsertContext?: (path: string) => void;
  selectedPath: string | null;
  onSelectFile: (path: string) => void;
}

function FileRows({ entries, depth = 0, expanded, children, childrenError, loadingPath, onToggle, onRetry, onInsertContext, selectedPath, onSelectFile }: FileRowsProps) {
  const { t } = useTranslation();
  return entries.map((entry) => {
    const isExpanded = entry.is_dir && expanded.has(entry.path);
    return (
      // Tooltip 包裹 span 是 inline-flex，[&>span]:w-full 让它撑满行宽，
      // 保住按钮的整行点击区域与截断布局（否则行塌缩成内容宽）。
      <div key={entry.path} className="[&>span]:w-full">
        <Tooltip content={t(entry.is_dir ? "sidebarPanel.expandPath" : "sidebarPanel.addPath", { path: entry.path })}>
          <button
            type="button"
            aria-expanded={entry.is_dir ? isExpanded : undefined}
            className={`w-full text-left text-sm transition-colors flex items-center gap-1 rounded py-0.5 ${entry.is_dir ? "text-content-2 hover:bg-surface-2" : "text-content-3 hover:bg-surface-2 cursor-pointer"} ${selectedPath === entry.path ? "bg-surface-3 text-content" : ""}`}
            style={{ paddingLeft: depth * 12 }}
            onClick={() => {
              if (entry.is_dir) onToggle(entry.path);
              else {
                onSelectFile(entry.path);
                onInsertContext?.(entry.path);
              }
            }}
            aria-label={t(entry.is_dir ? "sidebarPanel.expandName" : "sidebarPanel.addFile", { name: entry.name, path: entry.path })}
          >
            <Icon name={entry.is_dir ? (isExpanded ? "chevronDown" : "chevronRight") : "file"} size={14} className={entry.is_dir ? "text-warning" : "text-content-4"} />
            <span className="truncate">{entry.name}</span>
          </button>
        </Tooltip>
        {isExpanded && (
          loadingPath === entry.path ? (
            <div className="text-xs text-content-4 py-1" style={{ paddingLeft: (depth + 1) * 12 }}>{t("sidebarPanel.loading")}</div>
          ) : childrenError.has(entry.path) ? (
            <div className="text-xs text-danger py-1" style={{ paddingLeft: (depth + 1) * 12 }}>
              {t("sidebarPanel.loadFailed")}
              <button type="button" className="underline ml-1" onClick={() => onRetry(entry.path)}>{t("sidebarPanel.retry")}</button>
            </div>
          ) : (
            <FileRows
              entries={children[entry.path] ?? []}
              depth={depth + 1}
              expanded={expanded}
              children={children}
              childrenError={childrenError}
              loadingPath={loadingPath}
              onToggle={onToggle}
              onRetry={onRetry}
              onInsertContext={onInsertContext}
              selectedPath={selectedPath}
              onSelectFile={onSelectFile}
            />
          )
        )}
      </div>
    );
  });
}

/** 文件树（数据来自 /api/files），点击文件注入聊天上下文。 */
export function FileExplorerPanel({ onInsertContext }: { onInsertContext?: (path: string) => void }) {
  const { t } = useTranslation();
  const [files, setFiles] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [children, setChildren] = useState<Record<string, FileEntry[]>>({});
  const [error, setError] = useState(false);
  const [childrenError, setChildrenError] = useState<Set<string>>(new Set());
  const [loadingPath, setLoadingPath] = useState<string | null>(null);
  const [selectedPath, setSelectedPath] = useState<string | null>(null);

  // 子目录加载失败只记入 childrenError 内联展示，不动整棵树；根目录失败才置全局 error。
  const load = (path = "") => {
    if (path) {
      setLoadingPath(path);
      setChildrenError((prev) => {
        if (!prev.has(path)) return prev;
        const next = new Set(prev);
        next.delete(path);
        return next;
      });
    } else setLoading(true);
    fetchProjectFiles(path)
      .then((entries) => {
        if (path) setChildren((prev) => ({ ...prev, [path]: entries }));
        else { setFiles(entries); setError(false); }
        setLoading(false);
        setLoadingPath(null);
      })
      .catch(() => {
        setLoading(false);
        setLoadingPath(null);
        if (path) setChildrenError((prev) => new Set(prev).add(path));
        else setError(true);
      });
  };
  // 统一刷新策略：挂载加载 + 窗口重聚焦/恢复可见重载（只刷根树；展开的
  // 子目录按需重取，不随窗口恢复全部刷新）。
  usePanelRefresh(() => load());

  const toggleDir = (path: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else { next.add(path); if (!children[path]) load(path); }
      return next;
    });
  };

  return (
    <div>
      <PanelHeader
        icon="files"
        title={t("sidebarPanel.projectFiles")}
        action={loading ? <LoadingSkeleton className="inline-flex" message={t("sidebarPanel.loading")} /> : undefined}
      />
      <div className="p-3">
        <p className="mb-2 text-xs text-content-4">{t("sidebarPanel.fileHint")}</p>
        {loading && files.length === 0 ? (
          <div className="space-y-1">
            {[1, 2, 3, 4, 5].map((i) => (
              <div key={i} className="h-4 shimmer rounded" />
            ))}
          </div>
        ) : error ? (
          <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="underline ml-1" onClick={() => load()}>{t("sidebarPanel.retry")}</button></p>
        ) : files.length === 0 ? (
          <PanelEmptyState>{t("sidebarPanel.emptyProject")}</PanelEmptyState>
        ) : (
          <div className="space-y-0.5">
            <FileRows
              entries={files}
              expanded={expanded}
              children={children}
              childrenError={childrenError}
              loadingPath={loadingPath}
              onToggle={toggleDir}
              onRetry={load}
              onInsertContext={onInsertContext}
              selectedPath={selectedPath}
              onSelectFile={setSelectedPath}
            />
          </div>
        )}
      </div>
    </div>
  );
}
