import { useState, useEffect, useRef, useCallback } from "react";

interface Props {
  onClose: () => void;
  onNewSession: () => void;
  onToggleTheme: () => void;
  onToggleSidebar: () => void;
  onToggleBottomPanel: () => void;
}

interface Command {
  id: string;
  label: string;
  shortcut: string;
  action: () => void;
  category: string;
}

export function CommandPalette({ onClose, ...actions }: Props) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const commands: Command[] = [
    { id: "new-session", label: "New Session", shortcut: "Ctrl+N", action: actions.onNewSession, category: "Session" },
    { id: "toggle-sidebar", label: "Toggle Sidebar", shortcut: "Ctrl+B", action: actions.onToggleSidebar, category: "View" },
    { id: "toggle-bottom", label: "Toggle Bottom Panel", shortcut: "Ctrl+J", action: actions.onToggleBottomPanel, category: "View" },
    { id: "toggle-theme", label: "Toggle Dark/Light Theme", shortcut: "Ctrl+T", action: actions.onToggleTheme, category: "Appearance" },
    { id: "mode-build", label: "Switch to Build Mode", shortcut: "", action: () => {}, category: "Mode" },
    { id: "mode-plan", label: "Switch to Plan Mode", shortcut: "", action: () => {}, category: "Mode" },
    { id: "compact", label: "Compact Context", shortcut: "/compact", action: () => {}, category: "Chat" },
    { id: "clear", label: "Clear Chat", shortcut: "/clear", action: () => {}, category: "Chat" },
    { id: "cost", label: "Show Token Usage", shortcut: "/cost", action: () => {}, category: "Chat" },
    { id: "undo", label: "Undo Last Change", shortcut: "/undo", action: () => {}, category: "Git" },
    { id: "diff", label: "Show Diff", shortcut: "/diff", action: () => {}, category: "Git" },
    { id: "skills", label: "List Skills", shortcut: "/skill", action: () => {}, category: "Skills" },
    { id: "route-auto", label: "Enable Model Auto-Routing", shortcut: "/route auto", action: () => {}, category: "Model" },
    { id: "route-off", label: "Disable Model Routing", shortcut: "/route off", action: () => {}, category: "Model" },
    { id: "command-palette", label: "Command Palette", shortcut: "Ctrl+P", action: onClose, category: "General" },
  ];

  const filtered = query
    ? commands.filter((c) => c.label.toLowerCase().includes(query.toLowerCase()))
    : commands;

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useEffect(() => {
    setSelected(0);
  }, [query]);

  const execute = useCallback(
    (cmd: Command) => {
      cmd.action();
      onClose();
    },
    [onClose]
  );

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelected((s) => (s + 1) % filtered.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelected((s) => (s - 1 + filtered.length) % filtered.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (filtered[selected]) execute(filtered[selected]);
    } else if (e.key === "Escape") {
      onClose();
    }
  };

  return (
    <div
      className="fixed inset-0 z-modal flex items-start justify-center pt-[20vh] bg-black/40 overlay-enter"
      onClick={onClose}
    >
      <div
        className="w-[480px] max-w-[90vw] bg-surface border border-border-1 rounded-lg shadow-xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2 px-4 h-10 border-b border-border-1">
          <span className="text-content-3 text-sm">›</span>
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Type a command…"
            className="flex-1 bg-transparent text-content text-sm outline-none placeholder:text-content-4"
          />
        </div>
        <div className="max-h-64 overflow-y-auto py-1">
          {filtered.map((cmd, i) => (
            <button
              key={cmd.id}
              onClick={() => execute(cmd)}
              className={`w-full flex items-center gap-3 px-4 h-9 text-sm transition-colors ${
                i === selected ? "bg-brand-subtle text-content" : "text-content-2 hover:bg-surface-2"
              }`}
            >
              <span className="text-content-3 text-xs w-16">{cmd.category}</span>
              <span className="flex-1 text-left">{cmd.label}</span>
              <span className="text-content-4 text-xs font-mono">{cmd.shortcut}</span>
            </button>
          ))}
          {filtered.length === 0 && (
            <div className="px-4 py-6 text-center text-content-4 text-sm">No matching commands</div>
          )}
        </div>
      </div>
    </div>
  );
}
