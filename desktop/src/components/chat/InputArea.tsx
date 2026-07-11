import { useState, useRef, useEffect } from "react";
import { Icon } from "../common/Icons";

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
}

export function InputArea({ onSend, onStop, streaming }: Props) {
  const [text, setText] = useState("");
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
  }, [text]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (text.trim() && !streaming) {
      onSend(text.trim());
      setText("");
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  return (
    <form
      onSubmit={handleSubmit}
      className="flex gap-2 p-3 bg-surface border-t border-border shrink-0"
    >
      <textarea
        ref={textareaRef}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder="输入消息... (Shift+Enter 换行)"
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
  );
}
