import { useState, useRef, useEffect, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { slashCommandDescription, slashCommandsFor } from "@dtcloud/shared-ui/lib/slashCommands";
import { Icon, type IconName } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
  queuedCount?: number;
}

const COMMANDS = slashCommandsFor("desktop");

function commandIcon(name: string): IconName {
  if (name === "/clear") return "trash";
  if (name === "/help") return "helpCircle";
  if (name === "/webui") return "browser";
  if (name.includes("module")) return "dtcloud";
  return "settings";
}

export function InputArea({ onSend, onStop, streaming, queuedCount = 0 }: Props) {
  const { t, i18n } = useTranslation();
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
      (cmd) => cmd.name.includes(query)
        || cmd.aliases.some((alias) => alias.includes(query))
        || slashCommandDescription(cmd, i18n.language).toLowerCase().includes(query)
    );
  }, [i18n.language, text]);

  useEffect(() => {
    setShowCommands(text.startsWith("/") && filteredCommands.length > 0);
    setSelectedIdx(0);
  }, [text, filteredCommands.length]);

  // Scroll selected command into view
  useEffect(() => {
    if (!showCommands || !commandListRef.current) return;
    const el = commandListRef.current.children[selectedIdx] as HTMLElement;
    el?.scrollIntoView?.({ block: "nearest" });
  }, [selectedIdx, showCommands]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (text.trim()) {
      onSend(text.trim());
      setText("");
      setShowCommands(false);
    }
  };

  const handleCommandSelect = (cmd: (typeof COMMANDS)[number]) => {
    if (cmd.usage.includes("<")) {
      setText(`${cmd.name} `);
      setShowCommands(false);
      requestAnimationFrame(() => textareaRef.current?.focus());
      return;
    }
    onSend(cmd.name);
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
        if (cmd) handleCommandSelect(cmd);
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
              onClick={() => handleCommandSelect(cmd)}
              className={`w-full px-3 py-2 flex items-center gap-3 text-left transition-colors ${
                i === selectedIdx
                  ? "bg-surface-3 text-content"
                  : "text-muted hover:bg-surface-3 hover:text-content"
              }`}
            >
              <Icon name={commandIcon(cmd.name)} size={14} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-sm font-medium">{cmd.name}</div>
                <div className="text-xs text-muted truncate">
                  {slashCommandDescription(cmd, i18n.language)}
                </div>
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
