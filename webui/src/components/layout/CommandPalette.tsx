import { useState, useEffect, useRef, useCallback } from "react";

interface Props {
  onClose: () => void;
  onNewSession: () => void;
  onToggleTheme: () => void;
  onToggleSidebar: () => void;
  onClearChat?: () => void;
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
    { id: "new-session", label: "新建会话", shortcut: "Ctrl+N", action: actions.onNewSession, category: "会话" },
    { id: "toggle-sidebar", label: "切换侧边栏", shortcut: "Ctrl+B", action: actions.onToggleSidebar, category: "视图" },
    { id: "toggle-theme", label: "切换明暗主题", shortcut: "Ctrl+T", action: actions.onToggleTheme, category: "外观" },
    ...(actions.onClearChat ? [{ id: "clear", label: "清空聊天", shortcut: "", action: actions.onClearChat, category: "会话" }] : []),
    { id: "command-palette", label: "命令面板", shortcut: "Ctrl+P", action: onClose, category: "常规" },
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
      role="dialog"
      aria-modal="true"
      aria-label="Command palette"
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
            placeholder="输入命令…"
            aria-label="搜索命令"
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
            <div className="px-4 py-6 text-center text-content-4 text-sm">没有匹配的命令</div>
          )}
        </div>
      </div>
    </div>
  );
}
