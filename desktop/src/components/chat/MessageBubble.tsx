import { memo } from "react";
import { useTranslation } from "react-i18next";
import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";

interface Props {
  message: Message;
}

// memo + 自定义比较：消息落库后内容不再变化，流式期间 rAF 合帧引发的
// ChatPanel 重渲染不应让每条历史气泡重跑 renderMarkdown（O(N²) 源头之一）。
export const MessageBubble = memo(function MessageBubble({ message }: Props) {
  const { t } = useTranslation();
  const isUser = message.role === "user";
  const isTool = message.role === "tool";

  if (isTool) {
    return (
      <div className="flex justify-start items-start gap-2 px-1 animate-slideUp">
        <div className="w-6 h-6 rounded flex items-center justify-center shrink-0 mt-1 text-xs"
          style={{ background: "var(--color-success-light)", color: "var(--color-success)" }}
        >
          ⚙
        </div>
        <div className="text-xs rounded-lg px-3 py-2 max-w-[75%] font-mono leading-relaxed"
          style={{
            background: "var(--bg-tertiary)",
            border: "1px solid var(--border-light)",
            color: "var(--text-secondary)",
          }}
        >
          {message.content}
        </div>
      </div>
    );
  }

  return (
    <div className={`flex ${isUser ? "justify-end" : "justify-start"} items-start gap-2 px-1 animate-slideUp`}>
      {!isUser && (
        <div className="w-7 h-7 rounded-full flex items-center justify-center shrink-0 mt-0.5 text-xs font-bold"
          style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}
        >
          AI
        </div>
      )}
      <div
        className={`rounded-xl px-4 py-3 max-w-[75%] ${isUser ? "text-white" : "text-content"}`}
        style={{
          background: isUser ? "var(--color-primary)" : "var(--bg-surface)",
          border: isUser ? "none" : "1px solid var(--border-light)",
          boxShadow: "var(--shadow-sm)",
        }}
      >
        {isUser ? (
          <p className="whitespace-pre-wrap text-sm leading-relaxed">{message.content}</p>
        ) : (
          <div
            className="md-content max-w-none"
            dangerouslySetInnerHTML={{ __html: renderMarkdown(message.content) }}
          />
        )}
      </div>
      {isUser && (
        <div className="w-7 h-7 rounded-full flex items-center justify-center shrink-0 mt-0.5 text-xs font-bold text-white"
          style={{ background: "var(--color-primary)" }}
        >
          {t("chat.userAvatar")}
        </div>
      )}
    </div>
  );
}, (prev, next) =>
  prev.message.id === next.message.id &&
  prev.message.content === next.message.content &&
  prev.message.role === next.message.role
);