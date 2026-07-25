import { memo } from "react";
import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";

interface Props {
  message: Message;
}

/**
 * Memoized historical message bubble.
 *
 * Without `React.memo`, every parent re-render (and there are plenty —
 * each streaming delta triggers one) re-runs `MessageBubble` for every
 * historical message in the list, including a fresh `renderMarkdown()` call
 * on each. That's O(N) markdown re-parses per delta. With `React.memo` keyed
 * by `(message.id, message.content)`, a bubble whose content didn't change
 * is skipped entirely.
 *
 * The custom comparator matters: React.memo's default shallow check would
 * still re-render if any field on `message` changed. Since `id` and
 * `content` are the only fields we render, keying on those is enough.
 */
function MessageBubbleInner({ message }: Props) {
  const isUser = message.role === "user";
  const isTool = message.role === "tool";

  if (isTool) {
    return (
      <div className="msg-bubble flex justify-start">
        <div className="text-xs rounded px-3 py-2 max-w-[80%] font-mono"
          style={{
            background: "rgba(40, 167, 69, 0.15)",
            color: "var(--color-success)",
          }}
        >
          {message.content}
        </div>
      </div>
    );
  }

  return (
    <div className={`msg-bubble flex ${isUser ? "justify-end" : "justify-start"}`}>
      <div
        className={`rounded-lg px-4 py-3 max-w-[80%] ${
          isUser ? "text-white" : "text-content"
        }`}
        style={{
          background: isUser ? "var(--color-primary)" : "var(--bg-secondary)",
        }}
      >
        {isUser ? (
          <p className="whitespace-pre-wrap">{message.content}</p>
        ) : (
          <div
            className="md-content max-w-none"
            dangerouslySetInnerHTML={{ __html: renderMarkdown(message.content) }}
          />
        )}
      </div>
    </div>
  );
}

export const MessageBubble = memo(MessageBubbleInner, (prev, next) => {
  return (
    prev.message.id === next.message.id &&
    prev.message.content === next.message.content &&
    prev.message.role === next.message.role
  );
});
