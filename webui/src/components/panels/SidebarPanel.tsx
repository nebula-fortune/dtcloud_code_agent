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
      return <PlannedPanel label={panel} />;
  }
}

function FileExplorer() {
  return (
    <div className="p-3">
      <div className="flex items-center gap-1 text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">
        <Icon name="files" size={14} />
        <span>Project Files</span>
      </div>
      <div className="space-y-1">
        <FolderItem name="addons" open />
        <FolderItem name="addons_ai" />
        <FolderItem name="webui" />
        <FolderItem name="crates" />
        <FileItem name="AGENTS.md" />
        <FileItem name="ROADMAP.md" />
        <FileItem name="Cargo.toml" />
      </div>
      <p className="text-xs text-content-4 mt-4 border-t border-border-1 pt-3">
        File tree loads from the server when connected.
      </p>
    </div>
  );
}

function FolderItem({ name, open }: { name: string; open?: boolean }) {
  return (
    <div className="text-sm text-content-2 hover:text-content cursor-pointer">
      <span className="mr-1 text-content-4">{open ? "▾" : "▸"}</span>
      <Icon name="folder" size={14} className="inline mr-1 text-warning" />
      {name}
    </div>
  );
}

function FileItem({ name }: { name: string }) {
  return (
    <div className="text-sm text-content-2 hover:text-content cursor-pointer pl-5">
      <Icon name="file" size={14} className="inline mr-1 text-content-4" />
      {name}
    </div>
  );
}

function SearchPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Search</h3>
      <input
        placeholder="Search files…"
        className="w-full px-3 py-1.5 bg-base border border-border-1 rounded text-sm text-content outline-none focus:border-brand transition-colors"
      />
      <p className="text-xs text-content-4 mt-3">Full-text search across the project.</p>
    </div>
  );
}

function GitPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Git Changes</h3>
      <p className="text-xs text-content-4">Git status loads when connected to a project session.</p>
    </div>
  );
}

function SkillsPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Skills</h3>
      {[
        { name: "code-review", desc: "Code review checklist" },
        { name: "security-reviewer", desc: "Security audit" },
        { name: "dtcloud-module-dev", desc: "DTCloud module scaffolding" },
        { name: "odoo-best-practices", desc: "Odoo/DTCloud best practices" },
      ].map((s) => (
        <div key={s.name} className="mb-2 p-2 rounded bg-surface-2 hover:bg-surface-3 cursor-pointer transition-colors">
          <div className="text-sm text-content">{s.name}</div>
          <div className="text-xs text-content-4">{s.desc}</div>
        </div>
      ))}
    </div>
  );
}

function RulesPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Project Rules</h3>
      <p className="text-xs text-content-4">Coding conventions from AGENTS.md and .dtcloud-code.md are active.</p>
    </div>
  );
}

function MemoriesPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Memories</h3>
      <p className="text-xs text-content-4">Cross-session memory persists important context. Use /remember in chat.</p>
    </div>
  );
}

function McpPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">MCP Plugins</h3>
      <p className="text-xs text-content-4">Plugin list loads from ~/.dtcloud-code/config.toml.</p>
    </div>
  );
}

function ToolsPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Built-in Tools</h3>
      {[
        "read_file", "write_file", "edit_file", "Bash", "grep", "glob",
        "list_symbols", "web_search", "lsp_query", "subagent",
      ].map((t) => (
        <div key={t} className="text-xs font-mono text-content-3 py-0.5">{t}</div>
      ))}
    </div>
  );
}

function SettingsPanel() {
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">Settings</h3>
      <p className="text-xs text-content-4">Configuration from ~/.dtcloud-code/config.toml.</p>
    </div>
  );
}

function PlannedPanel({ label }: { label: string }) {
  return (
    <div className="p-3">
      <h2 className="text-xs font-semibold uppercase tracking-wide text-content-4 mb-3">{label}</h2>
      <p className="text-xs text-content-4">This panel is available via the TUI or desktop app.</p>
    </div>
  );
}
