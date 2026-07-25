import { memo, useEffect, useRef } from "react";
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
  // Ref to the markdown container so we can attach a single delegated
  // click handler that catches `.md-code-copy` clicks on any code block
  // inside. Event delegation (vs. per-block React handlers) keeps the
  // re-render cost at one listener per bubble regardless of how many
  // code blocks it contains.
  const mdRef = useRef<HTMLDivElement>(null);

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
    prev.message.role === next.message.role
  );
});
