import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import type { SidebarPanel as SP } from "../../types";

interface Props {
  panel: SP;
  sessionId?: string;
}

export function SidebarPanel({ panel }: Props) {
  switch (panel) {
    case "explorer":
      return <FileExplorer />;
    case "search":
      return <SearchPanel />;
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

function FileExplorer() {
  const [files, setFiles] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [children, setChildren] = useState<Record<string, FileEntry[]>>({});
  const [error, setError] = useState(false);

  const load = (path = "") => {
    setLoading(true);
    fetch(`/api/files${path ? `?path=${encodeURIComponent(path)}` : ""}`, { credentials: "include" })
      .then((r) => r.json())
      .then((data) => {
        if (path) setChildren((prev) => ({ ...prev, [path]: data.files ?? [] }));
        else setFiles(data.files ?? []);
        setError(false);
        setLoading(false);
      })
      .catch(() => { setLoading(false); setError(true); });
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
        <span>Files</span>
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
        <p className="text-xs text-content-4">No files found.</p>
      ) : (
        <div className="space-y-0.5">
          {files.map((f) => (
            <div key={f.path}>
            <button
              type="button"
              aria-expanded={f.is_dir ? expanded.has(f.path) : undefined}
              className={`w-full text-left text-sm hover:text-content transition-colors flex items-center gap-1 ${
                f.is_dir ? "text-content-2" : "text-content-3"
              }`}
              onClick={() => f.is_dir && toggleDir(f.path)}
            >
              <Icon
                name={f.is_dir ? (expanded.has(f.path) ? "folder" : "folder") : "file"}
                size={14}
                className={f.is_dir ? "text-warning" : "text-content-4"}
              />
              <span>{f.name}</span>
            </button>
            {f.is_dir && expanded.has(f.path) && (
              <div className="pl-4 border-l border-border-1 ml-1">
                {(children[f.path] ?? []).map((child) => <div key={child.path} className="text-xs text-content-3 py-0.5 truncate">{child.name}</div>)}
                {loading && !children[f.path] && <div className="text-xs text-content-4 py-1">加载中…</div>}
              </div>
            )}
            </div>
          ))}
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

  useEffect(() => {
    fetch("/api/skills", { credentials: "include" })
      .then((r) => r.json())
      .then((data) => setSkills(data.skills ?? []))
      .catch(() => {});
  }, []);

  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Skills</h3>
      {skills.length === 0 ? (
        <p className="text-xs text-content-4">No skills loaded. Add SKILL.md files to .dtcloud-code/skills/.</p>
      ) : (
        skills.map((s) => (
          <div key={s.name} className="mb-1 p-2 rounded bg-surface-2 hover:bg-surface-3 cursor-pointer transition-colors">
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

  useEffect(() => {
    fetch("/api/plugins", { credentials: "include" })
      .then((r) => r.json())
      .then((data) => setPlugins(data.plugins ?? []))
      .catch(() => {});
  }, []);

  return (
    <HelpPanel label="MCP Plugins" text="Configure in ~/.dtcloud-code/config.toml [plugins] section.">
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

function SearchPanel() {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const search = async (value: string) => {
    setQuery(value);
    if (!value.trim()) { setResults([]); return; }
    setLoading(true);
    try {
      const response = await fetch(`/api/search?q=${encodeURIComponent(value)}`, { credentials: "include" });
      if (response.ok) setResults(((await response.json()) as { results?: string[] }).results ?? []);
    } finally { setLoading(false); }
  };
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Search</h3>
      <input
        value={query}
        onChange={(e) => search(e.target.value)}
        placeholder="Search files…"
        className="w-full px-3 py-1.5 bg-base border border-border-1 rounded text-sm text-content outline-none focus:border-brand transition-colors"
      />
      {loading && <div className="mt-3 text-xs text-content-4">搜索中…</div>}
      {!loading && query && results.length === 0 && <div className="mt-3 text-xs text-content-4">未找到匹配内容</div>}
      {results.length > 0 && <div className="mt-3 space-y-1">{results.map((result) => <div key={result} className="truncate text-xs text-content-3" title={result}>{result}</div>)}</div>}
    </div>
  );
}

function GitPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Git</h3>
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
  return <HelpPanel label="Project Rules" text="Coding conventions from AGENTS.md and .dtcloud-code.md are active." />;
}

function MemoriesPanel() {
  return <HelpPanel label="Memories" text="Cross-session memory persists important context. Use /remember in chat." />;
}

function ToolsPanel() {
  const tools = [
    "read_file", "write_file", "edit_file", "Bash", "grep", "glob",
    "list_symbols", "web_search", "lsp_query", "subagent", "repo_map",
  ];
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Tools ({tools.length})</h3>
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
