import { memo } from "react";
import { useTranslation } from "react-i18next";
import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";

interface Props {
  message: Message;
}

/**
 * 单条消息气泡。
 *
 * 视觉设计：
 * - user 气泡：主色渐变背景 + 白字 + 右对齐 + 右侧主色头像
 * - assistant 气泡：surface 背景卡片 + 主色左边框 + 左侧渐变 AI 头像
 * - tool 气泡：紧凑的内联卡片
 * 用 React.memo + 自定义比较避免历史消息重渲染（流式时关键性能优化）。
 */
export const MessageBubble = memo(function MessageBubble({ message }: Props) {
  const { t } = useTranslation();
  const isUser = message.role === "user";
  const isTool = message.role === "tool";

  if (isTool) {
    return (
      <div className="flex justify-start items-start gap-2 px-1 animate-slideUp">
        <div className="w-6 h-6 rounded-md flex items-center justify-center shrink-0 mt-0.5 text-xs"
          style={{ background: "var(--color-success-light)", color: "var(--color-success)" }}
        >
          ⚙
        </div>
        <div className="text-xs rounded-md px-3 py-2 max-w-[75%] font-mono leading-relaxed"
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
    <div className={`flex ${isUser ? "justify-end" : "justify-start"} items-start gap-2.5 px-1 animate-slideUp`}>
      {/* AI 头像：渐变背景，比纯色更有质感 */}
      {!isUser && (
        <div className="w-8 h-8 rounded-full flex items-center justify-center shrink-0 mt-0.5 text-xs font-bold shadow-sm"
          style={{
            background: "linear-gradient(135deg, var(--color-primary), var(--color-primary-light))",
            color: "#fff",
            border: "1px solid var(--color-primary)",
          }}
        >
          AI
        </div>
      )}

      {/* 气泡本体 */}
      <div
        className={`${isUser ? "rounded-2xl rounded-tr-sm" : "rounded-2xl rounded-tl-sm"} px-4 py-2.5 max-w-[78%] ${isUser ? "text-white" : "text-content"}`}
        style={{
          background: isUser
            ? "linear-gradient(135deg, var(--color-primary), color-mix(in srgb, var(--color-primary) 80%, #000 20%))"
            : "var(--bg-surface)",
          border: isUser ? "none" : "1px solid var(--border-light)",
          boxShadow: isUser
            ? "0 2px 8px color-mix(in srgb, var(--color-primary) 30%, transparent)"
            : "var(--shadow-sm)",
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

      {/* 用户头像 */}
      {isUser && (
        <div className="w-8 h-8 rounded-full flex items-center justify-center shrink-0 mt-0.5 text-xs font-bold text-white shadow-sm"
          style={{
            background: "linear-gradient(135deg, var(--color-primary), color-mix(in srgb, var(--color-primary) 70%, #fff 30%))",
            border: "1px solid color-mix(in srgb, var(--color-primary) 60%, #fff 40%)",
          }}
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
