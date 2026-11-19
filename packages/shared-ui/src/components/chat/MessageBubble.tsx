import { memo, useEffect, useMemo, useRef, useState, useCallback } from "react";
import { useTranslation } from "react-i18next";
import type { Message } from "../../types/chat";
import { renderMarkdown } from "../../lib/markdown";
import { Icon } from "../Icons";
import { useToast } from "../Toast";

export interface MessageBubbleProps {
  message: Message;
  /** 消息级分支入口（webui）；端无分支能力时不传，按钮不渲染。 */
  onBranch?: (seq: number) => void;
  branching?: boolean;
  /** 重新生成入口（仅最后一条 assistant 气泡注入）；不可用时不传。 */
  onRegenerate?: () => void;
}

/**
 * Memoized historical message bubble（两端共享）。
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
function MessageBubbleInner({ message, onBranch, branching = false, onRegenerate }: MessageBubbleProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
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

  // The bubble still re-renders on clipboard/toast state changes and on i18n
  // subscription updates. Memoize the parse+sanitize pass so those re-renders
  // don't re-run markdown over the whole message; the copy labels are part of
  // the key because a language switch must regenerate the code-block buttons.
  const copyLabel = t("markdown.copy");
  const copyAriaLabel = t("markdown.copyCode");
  const renderedHtml = useMemo(
    () =>
      isUser || isTool
        ? ""
        : renderMarkdown(message.content, {
            codeCopy: { label: copyLabel, ariaLabel: copyAriaLabel },
          }),
    [isUser, isTool, message.content, copyLabel, copyAriaLabel]
  );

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
        btn.textContent = t("markdown.copied");
        btn.classList.add("copied");
        btn.setAttribute("aria-label", t("markdown.copied"));
        setTimeout(() => {
          btn.textContent = original;
          btn.classList.remove("copied");
          btn.setAttribute("aria-label", t("markdown.copyCode"));
        }, 1500);
      } catch (err) {
        // 剪贴板被权限策略拒绝时按钮不会有任何视觉变化，必须给用户兜底提示。
        console.error("clipboard write failed:", err);
        toast(t("markdown.copyFailed"), "error");
      }
    };
    el.addEventListener("click", onClick);
    return () => el.removeEventListener("click", onClick);
  }, [message.content, t, toast]); // re-bind on content change (bubble re-mounts naturally)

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
      toast(t("markdown.copyFailed"), "error");
    }
  }, [message.content, t, toast]);

  // 操作区放在气泡内部右上角，三种气泡共用复制能力；只有具备稳定
  // 持久化序号的用户/助手历史消息才显示分支入口（端未注入 onBranch 时不渲染）。
  const actions = (
    <span className="msg-actions">
      {onBranch && branchSeq !== undefined && message.branchable !== false && (
        <button
          type="button"
          onClick={() => onBranch(branchSeq)}
          disabled={branching}
          aria-label={t(branching ? "chat.message.branching" : "chat.message.branch")}
          title={t(branching ? "chat.message.branching" : "chat.message.branch")}
          className="msg-action-btn"
        >
          <Icon name={branching ? "loading" : "branch"} size={12} className={branching ? "animate-spin" : ""} />
        </button>
      )}
      {onRegenerate && (
        <button
          type="button"
          onClick={onRegenerate}
          aria-label={t("chat.message.regenerate")}
          className="msg-action-btn"
        >
          <Icon name="refresh" size={12} />
        </button>
      )}
      <button
        type="button"
        onClick={handleCopy}
        aria-label={t(copied ? "chat.message.copied" : "chat.message.copy")}
        title={t(copied ? "chat.message.copied" : "chat.message.copy")}
        className={`msg-action-btn ${copied ? "copied" : ""}`}
      >
        <Icon name={copied ? "check" : "copy"} size={12} />
      </button>
    </span>
  );

  if (isTool) {
    return (
      <article className="msg-bubble border-b border-border-1/70 py-3">
        <div className="relative mx-auto w-full max-w-[880px] border-l-2 border-success px-4 py-1 font-mono text-xs text-success whitespace-pre-wrap break-words">
          {actions}
          {message.content}
        </div>
      </article>
    );
  }

  return (
    <article className={`msg-bubble py-4 ${isUser ? "bg-surface-2/55" : "bg-base"}`}>
      <div className="relative mx-auto w-full max-w-[880px] px-5">
        <div className={`mb-2 text-xs font-semibold ${isUser ? "text-brand" : "text-content-3"}`}>
          {t(isUser ? "chat.message.you" : "chat.message.agent")}
        </div>
        {actions}
        {isUser ? (
          <p className="whitespace-pre-wrap text-sm leading-6 text-content-1">{message.content}</p>
        ) : (
          <div
            ref={mdRef}
            className="md-content max-w-none text-content-2"
            dangerouslySetInnerHTML={{ __html: renderedHtml }}
          />
        )}
      </div>
    </article>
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
    prev.onBranch === next.onBranch &&
    prev.onRegenerate === next.onRegenerate
  );
});
