import { useState, useRef, useEffect, useMemo } from "react";
import { Icon } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  onContextOpen: () => void;
  streaming: boolean;
}

const COMMANDS = [
  { name: "/clear", desc: "清空对话历史", icon: "trash" as const },
  { name: "/help", desc: "查看帮助信息", icon: "helpCircle" as const },
  { name: "/webui", desc: "在浏览器中打开 WebUI", icon: "browser" as const },
  { name: "/compact", desc: "压缩对话历史（桌面端自动管理）", icon: "compress" as const },
  { name: "/mode", desc: "查看/切换执行模式 (plan/build/auto/yolo)", icon: "settings" as const },
  { name: "/model", desc: "查看/切换模型（支持 provider/model 格式）", icon: "settings" as const },
  { name: "/bg", desc: "后台执行任务（CLI 专属）", icon: "terminal" as const },
  { name: "/distill", desc: "自动技能提炼（CLI 专属）", icon: "skills" as const },
  { name: "/create-module", desc: "创建 DTCloud 模块", icon: "dtcloud" as const },
  { name: "/delete-module", desc: "删除 DTCloud 模块", icon: "dtcloud" as const },
  { name: "/list-modules", desc: "列出所有 DTCloud 模块", icon: "dtcloud" as const },
];

export function InputArea({ onSend, onStop, onContextOpen, streaming }: Props) {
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

  // Filter commands based on input
  const filteredCommands = useMemo(() => {
    if (!text.startsWith("/")) return [];
    const query = text.toLowerCase();
    return COMMANDS.filter(
      (cmd) => cmd.name.includes(query) || cmd.desc.includes(query)
    );
  }, [text]);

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
    if (text.trim() && !streaming) {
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

    if (e.key === "Enter" && !e.shiftKey) {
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
                <div className="text-xs text-muted truncate">{cmd.desc}</div>
              </div>
            </button>
          ))}
        </div>
      )}

      <form
        onSubmit={handleSubmit}
        className="flex gap-2 p-3 bg-surface border-t border-border shrink-0"
      >
        <button
          type="button"
          onClick={onContextOpen}
          disabled={streaming}
          className="w-10 shrink-0 flex items-center justify-center rounded border border-border text-muted hover:text-content hover:bg-surface-3 disabled:opacity-50 disabled:cursor-not-allowed"
          title="引用文件"
          aria-label="引用文件"
        >
          <Icon name="file" size={16} />
        </button>
        <textarea
          ref={textareaRef}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={handleKeyDown}
          placeholder="输入消息... (Shift+Enter 换行，输入 / 查看命令)"
          disabled={streaming}
          rows={1}
          className="flex-1 px-4 py-2.5 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary transition-colors disabled:opacity-50 resize-none min-h-[40px] max-h-[200px]"
        />
        {streaming ? (
          <button
            type="button"
            onClick={onStop}
            aria-label="停止生成"
            className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors shrink-0 flex items-center gap-1.5"
            style={{ background: "var(--color-danger)" }}
          >
            <Icon name="stop" size={16} />
            停止
          </button>
        ) : (
          <button
            type="submit"
            disabled={!text.trim()}
            aria-label="发送消息"
            className="px-4 py-2.5 text-white rounded text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed shrink-0 flex items-center gap-1.5"
            style={{ background: "var(--color-primary)" }}
          >
            <Icon name="send" size={16} />
            发送
          </button>
        )}
      </form>
    </div>
  );
}
