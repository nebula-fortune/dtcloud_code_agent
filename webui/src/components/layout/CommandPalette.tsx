import { useState, useEffect, useRef, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";
import { Modal } from "@dtcloud/shared-ui/components/overlay/Modal";
import { displayShortcut } from "../../lib/shortcuts";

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
  const resultsRef = useRef<HTMLDivElement>(null);

  // 快捷键标注与 App 全局监听同源（lib/shortcuts.ts 注册表）；
  // "清空聊天"/"键盘快捷键" 是 palette-only 命令（无快捷键），追加在后。
  const commands: Command[] = [
    { id: "new-session", label: t("commands.newSession"), shortcut: displayShortcut("newSession"), action: actions.onNewSession, category: t("commands.categorySession"), icon: "chat" },
    { id: "toggle-sidebar", label: t("commands.toggleSidebar"), shortcut: displayShortcut("toggleSidebar"), action: actions.onToggleSidebar, category: t("commands.categoryView"), icon: "panelLeft" },
    { id: "toggle-theme", label: t("commands.toggleTheme"), shortcut: displayShortcut("toggleTheme"), action: actions.onToggleTheme, category: t("commands.categoryAppearance"), icon: "sun" },
    ...(actions.onClearChat ? [{ id: "clear", label: t("commands.clearChat"), shortcut: "", action: actions.onClearChat, category: t("commands.categorySession"), icon: "close" as IconName }] : []),
    { id: "shortcuts", label: t("commands.keyboardShortcuts"), shortcut: "", action: actions.onShowShortcuts, category: t("commands.categoryGeneral"), icon: "helpCircle" },
    { id: "command-palette", label: t("commands.title"), shortcut: displayShortcut("togglePalette"), action: onClose, category: t("commands.categoryGeneral"), icon: "search" },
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
      if (filtered.length === 0) return;
      setSelected((s) => (s + 1) % filtered.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (filtered.length === 0) return;
      setSelected((s) => (s - 1 + filtered.length) % filtered.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (filtered[selected]) execute(filtered[selected]);
    }
  };

  // 遮罩/Esc/焦点陷阱/进出场动画统一由 shared Modal 提供；palette 无可见标题，用 label。
  // position="top" + max-w-xl 恢复迁移前的顶部 12vh / 576px 布局（size 档最大 lg=512px，
  // 故宽度经 className 覆盖；Tailwind 同组工具类按 scale 序生成，max-w-xl 胜出）。
  // 皮肤 className 保持原视觉（rounded-md/border-2/shadow-md）。
  return (
    <Modal
      open
      onClose={onClose}
      size="md"
      position="top"
      label={t("commands.title")}
      className="max-w-xl rounded-md border border-border-2 bg-surface shadow-md"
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
      <div className="flex h-8 items-center border-b border-border-1 bg-base px-3 text-xs font-medium text-content-3">{t("commands.section")}</div>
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
            <span className="text-xs text-content-3">{cmd.category}</span>
            {cmd.shortcut && (
              <kbd className="rounded border border-border-1 bg-surface-2 px-1.5 py-0.5 font-mono text-xs text-content-4">{cmd.shortcut}</kbd>
            )}
          </button>
        ))}
        {filtered.length === 0 && (
          <div className="px-4 py-6 text-center text-content-4 text-sm">{t("commands.empty")}</div>
        )}
      </div>
    </Modal>
  );
}
