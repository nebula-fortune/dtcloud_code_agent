import { useState, useEffect, useRef, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";
import { useFocusTrap } from "@dtcloud/shared-ui/hooks/useFocusTrap";

interface Props {
  onClose: () => void;
  onNewSession: () => void;
  onToggleTheme: () => void;
  onToggleSidebar: () => void;
  onShowShortcuts: () => void;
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
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  const resultsRef = useRef<HTMLDivElement>(null);

  const commands: Command[] = [
    { id: "new-session", label: t("commands.newSession"), shortcut: "Ctrl+N", action: actions.onNewSession, category: t("commands.categorySession"), icon: "chat" },
    { id: "toggle-sidebar", label: t("commands.toggleSidebar"), shortcut: "Ctrl+B", action: actions.onToggleSidebar, category: t("commands.categoryView"), icon: "panelLeft" },
    { id: "toggle-theme", label: t("commands.toggleTheme"), shortcut: "Ctrl+T", action: actions.onToggleTheme, category: t("commands.categoryAppearance"), icon: "sun" },
    ...(actions.onClearChat ? [{ id: "clear", label: t("commands.clearChat"), shortcut: "", action: actions.onClearChat, category: t("commands.categorySession"), icon: "close" as IconName }] : []),
    { id: "shortcuts", label: t("commands.keyboardShortcuts"), shortcut: "", action: actions.onShowShortcuts, category: t("commands.categoryGeneral"), icon: "helpCircle" },
    { id: "command-palette", label: t("commands.title"), shortcut: "Ctrl+P", action: onClose, category: t("commands.categoryGeneral"), icon: "search" },
  ];

  const filtered = query
    ? commands.filter((c) => c.label.toLowerCase().includes(query.toLowerCase()))
    : commands;

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  // Esc 由输入框的 handleKeyDown 处理，这里只管 Tab 陷阱与关闭后的焦点归还
  useFocusTrap(dialogRef);

  useEffect(() => {
    setSelected(0);
  }, [query]);

  // 键盘选中项保持在可视区内
  useEffect(() => {
    resultsRef.current
      ?.querySelector<HTMLElement>(`#palette-item-${selected}`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [selected, filtered.length]);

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
    >
      <div
        ref={dialogRef}
        className="w-full max-w-xl overflow-hidden rounded-md border border-border-2 bg-surface shadow-md"
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={t("commands.title")}
      >
        <div className="flex h-12 items-center gap-3 border-b border-border-1 px-3">
          <Icon name="search" size={17} className="shrink-0 text-brand" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            role="combobox"
            aria-controls="command-palette-results"
            aria-expanded={filtered.length > 0}
            aria-activedescendant={filtered[selected] ? `palette-item-${selected}` : undefined}
            aria-autocomplete="list"
            placeholder={t("commands.placeholder")}
            aria-label={t("commands.search")}
            className="min-w-0 flex-1 bg-transparent text-sm text-content-1 outline-none placeholder:text-content-3"
          />
          <button type="button" onClick={onClose} className="grid h-7 w-7 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content-1" aria-label={t("commands.close")}>
            <Icon name="close" size={14} />
          </button>
        </div>
        <div className="flex h-8 items-center border-b border-border-1 bg-base px-3 text-[11px] font-medium text-content-3">{t("commands.section")}</div>
        <div ref={resultsRef} id="command-palette-results" role="listbox" className="max-h-72 min-h-14 overflow-y-auto py-1.5">
          {filtered.map((cmd, i) => (
            <button
              key={cmd.id}
              id={`palette-item-${i}`}
              role="option"
              aria-selected={i === selected}
              onClick={() => execute(cmd)}
              className={`relative flex h-10 w-full items-center gap-3 px-3 text-sm transition-colors ${
                i === selected ? "bg-brand-subtle text-content-1" : "text-content-2 hover:bg-surface-2"
              }`}
            >
              {i === selected && <span className="absolute inset-y-2 left-0 w-0.5 rounded-r bg-brand" />}
              <Icon name={cmd.icon} size={15} className={i === selected ? "text-brand" : "text-content-3"} />
              <span className="flex-1 text-left font-medium">{cmd.label}</span>
              <span className="text-[11px] text-content-3">{cmd.category}</span>
              {cmd.shortcut && (
                <kbd className="rounded border border-border-1 bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-content-4">{cmd.shortcut}</kbd>
              )}
            </button>
          ))}
          {filtered.length === 0 && (
            <div className="px-4 py-6 text-center text-content-4 text-sm">{t("commands.empty")}</div>
          )}
        </div>
      </div>
    </div>
  );
}
