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

  useEffect(() => {
    fetch("/api/files", { credentials: "include" })
      .then((r) => r.json())
      .then((data) => {
        setFiles(data.files ?? []);
        setLoading(false);
      })
      .catch(() => setLoading(false));
  }, []);

  const toggleDir = (path: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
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
      {loading ? (
        <div className="space-y-1">
          {[1, 2, 3, 4, 5].map((i) => (
            <div key={i} className="h-4 shimmer rounded" />
          ))}
        </div>
      ) : files.length === 0 ? (
        <p className="text-xs text-content-4">No files found.</p>
      ) : (
        <div className="space-y-0.5">
          {files.map((f) => (
            <div
              key={f.path}
              className={`text-sm cursor-pointer hover:text-content transition-colors flex items-center gap-1 ${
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
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Search</h3>
      <input
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="Search files…"
        className="w-full px-3 py-1.5 bg-base border border-border-1 rounded text-sm text-content outline-none focus:border-brand transition-colors"
      />
      {query && (
        <div className="mt-3 text-xs text-content-4">
          Type <code className="bg-surface-2 px-1 rounded">/grep {query}</code> in chat.
        </div>
      )}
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
