import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import type { SidebarPanel as SP } from "../../types";

interface Props {
  panel: SP;
  sessionId?: string;
  onInsertContext?: (path: string) => void;
}

export function SidebarPanel({ panel, onInsertContext }: Props) {
  switch (panel) {
    case "explorer":
      return <FileExplorer onInsertContext={onInsertContext} />;
    case "search":
      return <SearchPanel onInsertContext={onInsertContext} />;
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
      return <SettingsPanel />;
    default:
      return <div className="p-3 text-xs text-content-4">Panel: {panel}</div>;
  }
}

// ── File Explorer (fetches from /api/files) ──

interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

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
          title={entry.is_dir ? `展开 ${entry.path}` : `添加 ${entry.path} 到对话输入框`}
          aria-label={entry.is_dir ? `展开 ${entry.name}` : `添加文件 ${entry.path} 到对话`}
        >
          <Icon name={entry.is_dir ? (isExpanded ? "chevronDown" : "chevronRight") : "file"} size={14} className={entry.is_dir ? "text-warning" : "text-content-4"} />
          <span className="truncate">{entry.name}</span>
        </button>
        {isExpanded && (
          loadingPath === entry.path ? (
            <div className="text-xs text-content-4 py-1" style={{ paddingLeft: (depth + 1) * 12 }}>加载中…</div>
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
    fetch(`/api/files${path ? `?path=${encodeURIComponent(path)}` : ""}`, { credentials: "include" })
      .then((r) => r.json())
      .then((data) => {
        if (path) setChildren((prev) => ({ ...prev, [path]: data.files ?? [] }));
        else setFiles(data.files ?? []);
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
        <span>项目文件</span>
        <span className="font-normal normal-case text-content-4">点击文件添加到对话</span>
        {loading && <span className="ml-auto text-content-4 animate-pulse">...</span>}
      </div>
      {loading && files.length === 0 ? (
        <div className="space-y-1">
          {[1, 2, 3, 4, 5].map((i) => (
            <div key={i} className="h-4 shimmer rounded" />
          ))}
        </div>
      ) : error ? (
        <p className="text-xs text-danger">加载失败。<button className="underline ml-1" onClick={() => load()}>重试</button></p>
      ) : files.length === 0 ? (
        <p className="text-xs text-content-4">项目目录为空</p>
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

interface SkillEntry {
  name: string;
}

function SkillsPanel() {
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  const load = () => {
    setLoading(true);
    fetch("/api/skills", { credentials: "include" })
      .then((r) => { if (!r.ok) throw new Error(); return r.json(); })
      .then((data) => { setSkills(data.skills ?? []); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">已加载技能</h3>
      {loading ? <p className="text-xs text-content-4">加载中…</p> : error ? (
        <p className="text-xs text-danger">加载失败。<button className="ml-1 underline" onClick={load}>重试</button></p>
      ) : skills.length === 0 ? (
        <p className="text-xs text-content-4">当前没有可用技能</p>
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

interface PluginEntry {
  name: string;
  command: string;
}

function McpPanel() {
  const [plugins, setPlugins] = useState<PluginEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  const load = () => {
    setLoading(true);
    fetch("/api/plugins", { credentials: "include" })
      .then((r) => { if (!r.ok) throw new Error(); return r.json(); })
      .then((data) => { setPlugins(data.plugins ?? []); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  return (
    <HelpPanel label="MCP 插件" text="显示当前配置中已启用的 MCP 服务。">
      {loading && <p className="mt-2 text-xs text-content-4">加载中…</p>}
      {error && <p className="mt-2 text-xs text-danger">加载失败。<button className="ml-1 underline" onClick={load}>重试</button></p>}
      {!loading && !error && plugins.length === 0 && <p className="mt-2 text-xs text-content-4">当前没有已配置插件</p>}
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

function HelpPanel({ label, text, children }: { label: string; text: string; children?: React.ReactNode }) {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{label}</h3>
      <p className="text-xs text-content-4">{text}</p>
      {children}
    </div>
  );
}

function SearchPanel({ onInsertContext }: { onInsertContext?: (path: string) => void }) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(false);

  useEffect(() => {
    const value = query.trim();
    if (!value) { setResults([]); setLoading(false); setError(false); return; }
    const controller = new AbortController();
    const timer = window.setTimeout(async () => {
      setLoading(true);
      setError(false);
      try {
        const response = await fetch(`/api/search?q=${encodeURIComponent(value)}`, {
          credentials: "include",
          signal: controller.signal,
        });
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        setResults(((await response.json()) as { results?: string[] }).results ?? []);
      } catch (requestError) {
        if ((requestError as Error).name !== "AbortError") setError(true);
      } finally {
        if (!controller.signal.aborted) setLoading(false);
      }
    }, 300);
    return () => { window.clearTimeout(timer); controller.abort(); };
  }, [query]);
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">搜索</h3>
      <input
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="搜索项目文件…"
        aria-label="搜索项目文件内容"
        className="w-full px-3 py-1.5 bg-base border border-border-1 rounded text-sm text-content outline-none focus:border-brand transition-colors"
      />
      {loading && <div className="mt-3 text-xs text-content-4">搜索中…</div>}
      {!loading && error && <div className="mt-3 text-xs text-danger">搜索失败，请稍后重试</div>}
      {!loading && !error && query && results.length === 0 && <div className="mt-3 text-xs text-content-4">未找到匹配内容</div>}
      {results.length > 0 && <div className="mt-3 space-y-1">{results.map((result) => (
        <button key={result} type="button" className="block w-full truncate text-left text-xs text-content-3 hover:text-content" title={`添加 ${result} 到聊天`} onClick={() => onInsertContext?.(result)}>{result}</button>
      ))}</div>}
    </div>
  );
}

function GitPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">源代码管理</h3>
      <div className="space-y-2 text-sm">
        <div className="flex flex-col gap-1 pl-1">
          <span className="text-xs text-content-3">/diff — working tree vs HEAD</span>
          <span className="text-xs text-content-3">/changes — recent commits</span>
          <span className="text-xs text-content-3">/undo — revert last auto-commit</span>
          <span className="text-xs text-content-3">/discard &lt;file&gt; — revert single file</span>
        </div>
      </div>
    </div>
  );
}

function RulesPanel() {
  return <HelpPanel label="项目规则" text="已启用 AGENTS.md 和 .dtcloud-code.md 中的开发约定。" />;
}

function MemoriesPanel() {
  return <HelpPanel label="记忆" text="跨会话保存重要上下文，可在对话中使用 /remember。" />;
}

function ToolsPanel() {
  const [tools, setTools] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const load = () => {
    setLoading(true);
    fetch("/api/tools", { credentials: "include" })
      .then((r) => { if (!r.ok) throw new Error(); return r.json(); })
      .then((data) => { setTools(data.tools ?? []); setError(false); })
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">可用工具 ({tools.length})</h3>
      {loading && <p className="text-xs text-content-4">加载中…</p>}
      {error && <p className="text-xs text-danger">加载失败。<button className="ml-1 underline" onClick={load}>重试</button></p>}
      <div className="space-y-0.5">
        {tools.map((t) => (
          <div key={t} className="text-xs font-mono text-content-3 py-0.5">{t}</div>
        ))}
      </div>
    </div>
  );
}

function SettingsPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Settings</h3>
      <div className="space-y-3">
        <div className="flex items-center justify-between">
          <span className="text-sm text-content-2">Model Auto-Routing</span>
          <span className="text-xs text-content-4">Use /route auto in chat</span>
        </div>
        <p className="text-xs text-content-4">Configure in config.toml [routing]. Auto-selects best model by task type.</p>
      </div>
    </div>
  );
}
