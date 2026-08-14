import { lazy, Suspense, useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";
import { LoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import {
  fetchPlugins,
  fetchProjectFiles,
  fetchSkills,
  fetchTools,
  type FileEntry,
  type PluginEntry,
  type SkillEntry,
} from "../../lib/sidebarApi";
import type { SidebarPanel as SP } from "../../types";

const SearchPanel = lazy(() => import("./SearchPanel").then((module) => ({ default: module.SearchPanel })));
const SettingsPanel = lazy(() => import("./SettingsPanel").then((module) => ({ default: module.SettingsPanel })));

function LazyPanel({ children }: { children: React.ReactNode }) {
  const { t } = useTranslation();
  return (
    <Suspense fallback={<LoadingSkeleton className="p-3 text-xs" message={t("sidebarPanel.loading")} />}>
      {children}
    </Suspense>
  );
}

interface Props {
  panel: SP;
  onInsertContext?: (path: string) => void;
}

export function SidebarPanel({ panel, onInsertContext }: Props) {
  switch (panel) {
    case "explorer":
      return <FileExplorer onInsertContext={onInsertContext} />;
    case "search":
      return <LazyPanel><SearchPanel onInsertContext={onInsertContext} /></LazyPanel>;
    case "git":
      return <GitPanel />;
    case "skills":
      return <SkillsPanel />;
    case "rules":
      return <RulesPanel />;
    case "memories":
      return <MemoriesPanel />;
    case "mcp":
      return <McpPanel />;
    case "tools":
      return <ToolsPanel />;
    case "settings":
      return <LazyPanel><SettingsPanel /></LazyPanel>;
    default:
      return <div className="p-3 text-xs text-content-4">Panel: {panel}</div>;
  }
}

// ── File Explorer (fetches from /api/files) ──

interface FileRowsProps {
  entries: FileEntry[];
  depth?: number;
  expanded: Set<string>;
  children: Record<string, FileEntry[]>;
  loadingPath: string | null;
  onToggle: (path: string) => void;
  onInsertContext?: (path: string) => void;
  selectedPath: string | null;
  onSelectFile: (path: string) => void;
}

function FileRows({ entries, depth = 0, expanded, children, loadingPath, onToggle, onInsertContext, selectedPath, onSelectFile }: FileRowsProps) {
  const { t } = useTranslation();
  return entries.map((entry) => {
    const isExpanded = entry.is_dir && expanded.has(entry.path);
    return (
      <div key={entry.path}>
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
          title={t(entry.is_dir ? "sidebarPanel.expandPath" : "sidebarPanel.addPath", { path: entry.path })}
          aria-label={t(entry.is_dir ? "sidebarPanel.expandName" : "sidebarPanel.addFile", { name: entry.name, path: entry.path })}
        >
          <Icon name={entry.is_dir ? (isExpanded ? "chevronDown" : "chevronRight") : "file"} size={14} className={entry.is_dir ? "text-warning" : "text-content-4"} />
          <span className="truncate">{entry.name}</span>
        </button>
        {isExpanded && (
          loadingPath === entry.path ? (
            <div className="text-xs text-content-4 py-1" style={{ paddingLeft: (depth + 1) * 12 }}>{t("sidebarPanel.loading")}</div>
          ) : (
            <FileRows
              entries={children[entry.path] ?? []}
              depth={depth + 1}
              expanded={expanded}
              children={children}
              loadingPath={loadingPath}
              onToggle={onToggle}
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

function FileExplorer({ onInsertContext }: { onInsertContext?: (path: string) => void }) {
  const { t } = useTranslation();
  const [files, setFiles] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [children, setChildren] = useState<Record<string, FileEntry[]>>({});
  const [error, setError] = useState(false);
  const [loadingPath, setLoadingPath] = useState<string | null>(null);
  const [selectedPath, setSelectedPath] = useState<string | null>(null);

  const load = (path = "") => {
    if (path) setLoadingPath(path);
    else setLoading(true);
    fetchProjectFiles(path)
      .then((entries) => {
        if (path) setChildren((prev) => ({ ...prev, [path]: entries }));
        else setFiles(entries);
        setError(false);
        setLoading(false);
        setLoadingPath(null);
      })
      .catch(() => { setLoading(false); setLoadingPath(null); setError(true); });
  };
  useEffect(() => { load(); }, []);

  const toggleDir = (path: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else { next.add(path); if (!children[path]) load(path); }
      return next;
    });
  };

  return (
    <div className="p-3">
      <div className="flex items-center gap-1 text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">
        <Icon name="files" size={14} />
        <span>{t("sidebarPanel.projectFiles")}</span>
        <span className="font-normal normal-case text-content-4">{t("sidebarPanel.fileHint")}</span>
        {loading && (
          <LoadingSkeleton
            className="ml-auto inline-flex"
            message={t("sidebarPanel.loading")}
          />
        )}
      </div>
      {loading && files.length === 0 ? (
        <div className="space-y-1">
          {[1, 2, 3, 4, 5].map((i) => (
            <div key={i} className="h-4 shimmer rounded" />
          ))}
        </div>
      ) : error ? (
        <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="underline ml-1" onClick={() => load()}>{t("sidebarPanel.retry")}</button></p>
      ) : files.length === 0 ? (
        <p className="text-xs text-content-4">{t("sidebarPanel.emptyProject")}</p>
      ) : (
        <div className="space-y-0.5">
          <FileRows
            entries={files}
            expanded={expanded}
            children={children}
            loadingPath={loadingPath}
            onToggle={toggleDir}
            onInsertContext={onInsertContext}
            selectedPath={selectedPath}
            onSelectFile={setSelectedPath}
          />
        </div>
      )}
    </div>
  );
}

// ── Skills Panel (fetches from /api/skills) ──

function SkillsPanel() {
  const { t } = useTranslation();
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  const load = () => {
    setLoading(true);
    fetchSkills()
      .then((entries) => { setSkills(entries); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{t("sidebarPanel.skillsLoaded")}</h3>
      {loading ? <p className="text-xs text-content-4">{t("sidebarPanel.loading")}</p> : error ? (
        <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>
      ) : skills.length === 0 ? (
        <p className="text-xs text-content-4">{t("sidebarPanel.noSkills")}</p>
      ) : (
        skills.map((s) => (
          <div key={s.name} className="mb-1 p-2 rounded bg-surface-2">
            <div className="text-sm text-content font-mono">{s.name}</div>
          </div>
        ))
      )}
    </div>
  );
}

// ── MCP Plugins (fetches from /api/plugins) ──

function McpPanel() {
  const { t } = useTranslation();
  const [plugins, setPlugins] = useState<PluginEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  const load = () => {
    setLoading(true);
    fetchPlugins()
      .then((entries) => { setPlugins(entries); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  return (
    <HelpPanel label={t("sidebarPanel.mcpTitle")} text={t("sidebarPanel.mcpHelp")}>
      {loading && <p className="mt-2 text-xs text-content-4">{t("sidebarPanel.loading")}</p>}
      {error && <p className="mt-2 text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>}
      {!loading && !error && plugins.length === 0 && <p className="mt-2 text-xs text-content-4">{t("sidebarPanel.noPlugins")}</p>}
      {plugins.length > 0 && (
        <div className="mt-2 space-y-1">
          {plugins.map((p) => (
            <div key={p.name} className="text-xs text-content-3 font-mono">
              {p.name}
            </div>
          ))}
        </div>
      )}
    </HelpPanel>
  );
}

// ── Static placeholder panels ──

// 占位面板统一空态：图标 + 一句话说明 + 「即将推出」。
function EmptyPanel({ icon, title, description }: { icon: IconName; title: string; description: string }) {
  const { t } = useTranslation();
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{title}</h3>
      <div className="flex flex-col items-center gap-2 py-8 text-center">
        <Icon name={icon} size={24} className="text-content-4" />
        <p className="text-xs text-content-3">{description}</p>
        <span className="rounded border border-border-1 px-1.5 py-0.5 text-xs text-content-4">{t("sidebarPanel.comingSoon")}</span>
      </div>
    </div>
  );
}

function HelpPanel({ label, text, children }: { label: string; text: string; children?: React.ReactNode }) {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{label}</h3>
      <p className="text-xs text-content-4">{text}</p>
      {children}
    </div>
  );
}

function GitPanel() {
  const { t } = useTranslation();
  return <EmptyPanel icon="git" title={t("panel.git")} description={t("sidebarPanel.gitEmpty")} />;
}

function RulesPanel() {
  const { t } = useTranslation();
  return <EmptyPanel icon="rules" title={t("sidebarPanel.rulesTitle")} description={t("sidebarPanel.rulesEmpty")} />;
}

function MemoriesPanel() {
  const { t } = useTranslation();
  return <EmptyPanel icon="memories" title={t("panel.memories")} description={t("sidebarPanel.memoriesEmpty")} />;
}

function ToolsPanel() {
  const { t } = useTranslation();
  const [tools, setTools] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const load = () => {
    setLoading(true);
    fetchTools()
      .then((entries) => { setTools(entries); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{t("sidebarPanel.availableTools", { count: tools.length })}</h3>
      {loading && <p className="text-xs text-content-4">{t("sidebarPanel.loading")}</p>}
      {error && <p className="text-xs text-danger">{t("sidebarPanel.loadFailed")}<button className="ml-1 underline" onClick={load}>{t("sidebarPanel.retry")}</button></p>}
      <div className="space-y-0.5">
        {tools.map((t) => (
          <div key={t} className="text-xs font-mono text-content-3 py-0.5">{t}</div>
        ))}
      </div>
    </div>
  );
}
