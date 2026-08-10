import { memo } from "react";
import { useTranslation } from "react-i18next";
import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";
import { Icon } from "../common/Icons";

interface Props {
  message: Message;
}

/**
 * 单条消息气泡。
 *
 * 对话采用全宽工作记录流，保持代码、命令和长文本的可扫描性。
 * 用 React.memo + 自定义比较避免历史消息重渲染（流式时关键性能优化）。
 */
export const MessageBubble = memo(function MessageBubble({ message }: Props) {
  const { t } = useTranslation();
  const isUser = message.role === "user";
  const isTool = message.role === "tool";

  if (isTool) {
    return (
      <div className="chat-message-enter border-b border-border/70 px-3 py-2.5">
        <div className="flex items-start gap-2 border-l-2 border-success pl-2 text-xs text-muted">
          <Icon name="tools" size={13} className="mt-0.5 shrink-0 text-success" />
          <div className="min-w-0 whitespace-pre-wrap break-words font-mono leading-relaxed">
          {message.content}
          </div>
        </div>
      </div>
    );
  }

  return (
    <article className={`chat-message-enter border-b border-border/70 px-3 py-3 ${isUser ? "bg-surface-2" : "bg-surface"}`}>
      <header className="mb-2 flex items-center gap-2 text-[11px] font-semibold uppercase tracking-wide text-muted">
        <span className={`grid h-5 min-w-5 place-items-center rounded px-1 text-[10px] ${isUser ? "bg-surface-3 text-content-2" : "bg-primary-light text-primary"}`}>
          {isUser ? t("chat.userAvatar") : "AI"}
        </span>
        <span>{isUser ? t("chat.userAvatar") : t("chat.title")}</span>
      </header>
      <div className="min-w-0 pl-7 text-content">
        {isUser ? (
          <p className="whitespace-pre-wrap break-words text-sm leading-relaxed">{message.content}</p>
        ) : (
          <div
            className="md-content max-w-none"
            dangerouslySetInnerHTML={{ __html: renderMarkdown(message.content) }}
          />
        )}
      </div>
    </article>
  );
}, (prev, next) =>
  prev.message.id === next.message.id &&
  prev.message.content === next.message.content &&
  prev.message.role === next.message.role
);
