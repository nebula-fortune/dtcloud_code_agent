import { memo, useEffect, useRef, useState, useCallback } from "react";
import type { Message } from "../../types";
import { renderMarkdown } from "../../lib/markdown";
import { Icon } from "../common/Icons";

interface Props {
  message: Message;
  onBranch?: (seq: number) => void;
  branching?: boolean;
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
function MessageBubbleInner({ message, onBranch, branching = false }: Props) {
  const isUser = message.role === "user";
  const isTool = message.role === "tool";
  // Ref to the markdown container so we can attach a single delegated
  // click handler that catches `.md-code-copy` clicks on any code block
  // inside. Event delegation (vs. per-block React handlers) keeps the
  // re-render cost at one listener per bubble regardless of how many
  // code blocks it contains.
  const mdRef = useRef<HTMLDivElement>(null);
  const [copied, setCopied] = useState(false);
  const branchSeq = message.seq;

  useEffect(() => {
    const el = mdRef.current;
    if (!el) return;
    const onClick = async (e: MouseEvent) => {
      const target = e.target as HTMLElement;
      const btn = target.closest<HTMLButtonElement>(".md-code-copy");
      if (!btn) return;
      const pre = btn.parentElement?.querySelector<HTMLPreElement>("pre[data-code]");
      if (!pre) return;
      const text = pre.dataset.code ?? "";
      try {
        if (navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(text);
        } else {
          // Fallback for non-secure contexts where the Clipboard API
          // is gated (e.g. plain http). The deprecated `execCommand`
          // path still works as a last-resort.
          const ta = document.createElement("textarea");
          ta.value = text;
          ta.style.position = "fixed";
          ta.style.opacity = "0";
          document.body.appendChild(ta);
          ta.select();
          document.execCommand("copy");
          document.body.removeChild(ta);
        }
        // Visual ack: swap the label briefly so the user gets feedback.
        // The `.copied` CSS class also changes the border colour.
        const original = btn.textContent;
        btn.textContent = "✓";
        btn.classList.add("copied");
        setTimeout(() => {
          btn.textContent = original;
          btn.classList.remove("copied");
        }, 1500);
      } catch (err) {
        console.error("clipboard write failed:", err);
      }
    };
    el.addEventListener("click", onClick);
    return () => el.removeEventListener("click", onClick);
  }, [message.content]); // re-bind on content change (bubble re-mounts naturally)

  // 整条消息的复制:抄原始 content(markdown 源码,不是渲染后的 HTML)。
  // 与代码块上的 .md-code-copy 共存,后者只抄单段代码。
  // 视觉反馈用 copied 状态,1.5s 后自动复位。
  const handleCopy = useCallback(async () => {
    const text = message.content;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        // 非 secure context 兜底(老 execCommand)。
        const ta = document.createElement("textarea");
        ta.value = text;
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        document.body.appendChild(ta);
        ta.select();
        document.execCommand("copy");
        document.body.removeChild(ta);
      }
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch (err) {
      console.error("clipboard write failed:", err);
    }
  }, [message.content]);

  // 操作区放在气泡内部右上角，三种气泡共用复制能力；只有具备稳定
  // 持久化序号的用户/助手历史消息才显示分支入口。
  const actions = (
    <span className="msg-actions">
      {onBranch && branchSeq !== undefined && message.branchable !== false && (
        <button
          type="button"
          onClick={() => onBranch(branchSeq)}
          disabled={branching}
          aria-label={branching ? "正在创建分支" : "从此处分支"}
          title={branching ? "正在创建分支" : "从此处分支"}
          className="msg-action-btn"
        >
          <Icon name={branching ? "loading" : "branch"} size={12} className={branching ? "animate-spin" : ""} />
        </button>
      )}
      <button
        type="button"
        onClick={handleCopy}
        aria-label={copied ? "已复制" : "复制消息"}
        title={copied ? "已复制" : "复制消息"}
        className={`msg-action-btn ${copied ? "copied" : ""}`}
      >
        <Icon name={copied ? "check" : "copy"} size={12} />
      </button>
    </span>
  );

  if (isTool) {
    return (
      <div className="msg-bubble flex justify-start">
        <div
          className="relative text-xs rounded px-3 py-2 max-w-[80%] font-mono"
          style={{
            background: "rgba(40, 167, 69, 0.15)",
            color: "var(--color-success)",
          }}
        >
          {actions}
          {message.content}
        </div>
      </div>
    );
  }

  return (
    <div className={`msg-bubble flex ${isUser ? "justify-end" : "justify-start"}`}>
      <div
        className={`relative rounded-lg px-4 py-3 max-w-[80%] ${
          isUser ? "text-white" : "text-content"
        }`}
        style={{
          background: isUser ? "var(--color-primary)" : "var(--bg-secondary)",
        }}
      >
        {actions}
        {isUser ? (
          <p className="whitespace-pre-wrap">{message.content}</p>
        ) : (
          <div
            ref={mdRef}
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
    prev.message.role === next.message.role &&
    prev.message.seq === next.message.seq &&
    prev.message.branchable === next.message.branchable &&
    prev.branching === next.branching &&
    prev.onBranch === next.onBranch
  );
});
