import { useState, useEffect, useRef, useCallback } from "react";
import { Icon, type IconName } from "../common/Icons";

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
  icon: IconName;
}

export function CommandPalette({ onClose, ...actions }: Props) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const commands: Command[] = [
    { id: "new-session", label: "新建会话", shortcut: "Ctrl+N", action: actions.onNewSession, category: "会话", icon: "chat" },
    { id: "toggle-sidebar", label: "切换侧边栏", shortcut: "Ctrl+B", action: actions.onToggleSidebar, category: "视图", icon: "panelLeft" },
    { id: "toggle-theme", label: "切换明暗主题", shortcut: "Ctrl+T", action: actions.onToggleTheme, category: "外观", icon: "sun" },
    ...(actions.onClearChat ? [{ id: "clear", label: "清空聊天", shortcut: "", action: actions.onClearChat, category: "会话", icon: "close" as IconName }] : []),
    { id: "command-palette", label: "命令面板", shortcut: "Ctrl+P", action: onClose, category: "常规", icon: "search" },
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
      className="overlay-enter fixed inset-0 z-modal flex items-start justify-center bg-black/60 px-4 pt-[12vh] backdrop-blur-[1px]"
      onClick={onClose}
      role="presentation"
    >
      <div
        className="w-full max-w-xl overflow-hidden rounded-md border border-border-2 bg-surface shadow-md"
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label="命令面板"
      >
        <div className="flex h-12 items-center gap-3 border-b border-border-1 px-3">
          <Icon name="search" size={17} className="shrink-0 text-brand" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="输入命令…"
            aria-label="搜索命令"
            className="min-w-0 flex-1 bg-transparent text-sm text-content-1 outline-none placeholder:text-content-3"
          />
          <button type="button" onClick={onClose} className="grid h-7 w-7 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content-1" aria-label="关闭命令面板">
            <Icon name="close" size={14} />
          </button>
        </div>
        <div className="flex h-8 items-center border-b border-border-1 bg-base px-3 text-[11px] font-medium text-content-3">命令</div>
        <div className="max-h-72 min-h-14 overflow-y-auto py-1.5">
          {filtered.map((cmd, i) => (
            <button
              key={cmd.id}
              onClick={() => execute(cmd)}
              className={`relative flex h-10 w-full items-center gap-3 px-3 text-sm transition-colors ${
                i === selected ? "bg-brand-subtle text-content-1" : "text-content-2 hover:bg-surface-2"
              }`}
            >
              {i === selected && <span className="absolute inset-y-2 left-0 w-0.5 rounded-r bg-brand" />}
              <Icon name={cmd.icon} size={15} className={i === selected ? "text-brand" : "text-content-3"} />
              <span className="flex-1 text-left font-medium">{cmd.label}</span>
              <span className="text-[11px] text-content-3">{cmd.category}</span>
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
