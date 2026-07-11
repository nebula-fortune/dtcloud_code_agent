import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";

interface Props {
  message: Message;
}

export function MessageBubble({ message }: Props) {
  const isUser = message.role === "user";
  const isTool = message.role === "tool";

  if (isTool) {
    return (
      <div className="flex justify-start">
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
    <div className={`flex ${isUser ? "justify-end" : "justify-start"}`}>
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
