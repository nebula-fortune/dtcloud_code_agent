import { useState, useRef, useEffect, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
  queuedCount?: number;
}

// 模块级骨架：name/icon 不含文案，descKey 在组件内用 t() 翻译
const COMMANDS = [
  { name: "/clear", descKey: "chat.cmd.help.clear", icon: "trash" as const },
  { name: "/help", descKey: "chat.cmd.help.help", icon: "helpCircle" as const },
  { name: "/webui", descKey: "chat.cmd.help.webui", icon: "browser" as const },
  { name: "/compact", descKey: "chat.cmd.help.compact", icon: "compress" as const },
  { name: "/mode", descKey: "chat.cmd.help.mode", icon: "settings" as const },
  { name: "/model", descKey: "chat.cmd.help.model", icon: "settings" as const },
  { name: "/bg", descKey: "chat.cmd.help.bg", icon: "terminal" as const },
  { name: "/distill", descKey: "chat.cmd.help.distill", icon: "skills" as const },
  { name: "/create-module", descKey: "chat.cmd.help.createModule", icon: "dtcloud" as const },
  { name: "/delete-module", descKey: "chat.cmd.help.deleteModule", icon: "dtcloud" as const },
  { name: "/list-modules", descKey: "chat.cmd.help.listModules", icon: "dtcloud" as const },
];

export function InputArea({ onSend, onStop, streaming, queuedCount = 0 }: Props) {
  const { t } = useTranslation();
  const [text, setText] = useState("");
  const [showCommands, setShowCommands] = useState(false);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const commandListRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
  }, [text]);

  // Filter commands based on input（用翻译后的 desc 做匹配）
  const filteredCommands = useMemo(() => {
    if (!text.startsWith("/")) return [];
    const query = text.toLowerCase();
    return COMMANDS.filter(
      (cmd) => cmd.name.includes(query) || t(cmd.descKey).toLowerCase().includes(query)
    );
  }, [text, t]);

  useEffect(() => {
    setShowCommands(text.startsWith("/") && filteredCommands.length > 0);
    setSelectedIdx(0);
  }, [text, filteredCommands.length]);

  // Scroll selected command into view
  useEffect(() => {
    if (!showCommands || !commandListRef.current) return;
    const el = commandListRef.current.children[selectedIdx] as HTMLElement;
    el?.scrollIntoView({ block: "nearest" });
  }, [selectedIdx, showCommands]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (text.trim()) {
      onSend(text.trim());
      setText("");
      setShowCommands(false);
    }
  };

  const handleCommandSelect = (cmd: string) => {
    onSend(cmd);
    setText("");
    setShowCommands(false);
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (showCommands) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIdx((i) => (i + 1) % filteredCommands.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIdx((i) => (i - 1 + filteredCommands.length) % filteredCommands.length);
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        const cmd = filteredCommands[selectedIdx];
        if (cmd) handleCommandSelect(cmd.name);
        return;
      }
      if (e.key === "Escape") {
        setShowCommands(false);
        return;
      }
    }

    // Enter 提交：必须排除 IME 合成态（中文/日文输入法选词的 Enter），
    // 否则拼音选词会被当成发送消息，输入框被提前清空。
    // isComposing 为 true 表示用户正在用输入法组词；keyCode 229 是老式浏览器兜底。
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  return (
    <div className="relative">
      {/* Command palette */}
      {showCommands && (
        <div
          ref={commandListRef}
          className="absolute bottom-full left-3 right-3 mb-1 bg-surface-2 border border-border rounded-lg shadow-lg overflow-hidden z-50 max-h-60 overflow-y-auto"
        >
          {filteredCommands.map((cmd, i) => (
            <button
              key={cmd.name}
              onClick={() => handleCommandSelect(cmd.name)}
              className={`w-full px-3 py-2 flex items-center gap-3 text-left transition-colors ${
                i === selectedIdx
                  ? "bg-surface-3 text-content"
                  : "text-muted hover:bg-surface-3 hover:text-content"
              }`}
            >
              <Icon name={cmd.icon} size={14} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-sm font-medium">{cmd.name}</div>
                <div className="text-xs text-muted truncate">{t(cmd.descKey)}</div>
              </div>
            </button>
          ))}
        </div>
      )}

      <form
        onSubmit={handleSubmit}
        className="flex gap-2 p-3 bg-surface border-t border-border shrink-0"
      >
        <textarea
          ref={textareaRef}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={handleKeyDown}
          placeholder={streaming ? t("chat.input.streamingPlaceholder") : t("chat.input.placeholder")}
          rows={1}
          className="flex-1 px-4 py-2.5 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary transition-colors disabled:opacity-50 resize-none min-h-[40px] max-h-[200px]"
        />
        {streaming && (
          <button
            type="button"
            onClick={onStop}
            aria-label={t("chat.input.stopAria")}
            title={t("chat.input.stopAria")}
            className="w-10 h-10 text-danger border border-danger/50 rounded transition-colors shrink-0 grid place-items-center hover:bg-danger/10"
          >
            <Icon name="stop" size={16} />
          </button>
        )}
        <button
          type="submit"
          disabled={!text.trim()}
          aria-label={streaming ? t("chat.input.enqueueAria") : t("chat.input.sendAria")}
          className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed shrink-0 flex items-center gap-1.5"
          style={{ background: "var(--color-primary)" }}
        >
          <Icon name={streaming ? "clock" : "send"} size={16} />
          {streaming ? t("chat.input.enqueue") : t("chat.input.send")}
          {streaming && queuedCount > 0 && (
            <span className="inline-grid min-w-[18px] h-[18px] place-items-center rounded-full bg-white/20 px-1 text-[10px]" aria-hidden="true">
              {queuedCount}
            </span>
          )}
        </button>
      </form>
      {streaming && (
        <div className="px-3 pb-2 text-right text-[10px] text-muted" role="status">
          {t("chat.input.queueHint", { count: queuedCount })}
        </div>
      )}
    </div>
  );
}
