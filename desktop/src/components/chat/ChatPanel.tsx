import { useRef, useEffect, forwardRef, useImperativeHandle } from "react";
import { useTranslation } from "react-i18next";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { Icon } from "../common/Icons";

interface ChatPanelProps {
  onSendReady?: (send: (msg: string) => void) => void;
}

export const ChatPanel = forwardRef<{ send: (msg: string) => void }, ChatPanelProps>(
  function ChatPanel({ onSendReady }, ref) {
  const {
    messages,
    streaming,
    currentAssistant,
    reasoning,
    toolAnnotations,
    elapsed,
    formatElapsed,
    pendingQueue,
    removeFromQueue,
    send,
    stop,
  } = useChat();
  const { t } = useTranslation();

  const chatRef = useRef<HTMLDivElement>(null);
  const shouldFollowOutputRef = useRef(true);

  // Expose send function to parent
  useImperativeHandle(ref, () => ({ send: (msg: string) => send(msg) }), [send]);

  // Notify parent that send is ready
  useEffect(() => {
    onSendReady?.(send);
  }, [send, onSendReady]);

  // 滚动到底部：用 rAF 而非 setTimeout(10)，与流式 setState 同帧，
  // 避免 10ms 延迟和 ~16.7ms 的 rAF 不同步导致的滚动抖动。
  const scrollToBottom = () => {
    requestAnimationFrame(() => {
      if (chatRef.current && shouldFollowOutputRef.current) {
        chatRef.current.scrollTop = chatRef.current.scrollHeight;
      }
    });
  };

  const handleChatScroll = () => {
    const el = chatRef.current;
    if (!el) return;
    // 用户离底部超过 48px 视为"主动上滚查看历史"，停止自动跟随
    shouldFollowOutputRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
  };

  useEffect(() => {
    scrollToBottom();
  }, [messages, currentAssistant, toolAnnotations]);

  const handleSend = (text: string) => {
    shouldFollowOutputRef.current = true;
    send(text);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full relative">
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="chat" size={16} className="text-primary" />
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">{t("chat.title")}</span>
      </div>

      <div ref={chatRef} onScroll={handleChatScroll} className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
        {messages.map((msg) => (
          <MessageBubble key={msg.id} message={msg} />
        ))}

        {streaming && (
          <div className="flex flex-col gap-2">
                {/* 思考状态指示器 */}
                <div className="flex items-center gap-2 text-xs text-muted px-0.5">
                  <span className="relative flex w-2 h-2">
                    <span className="animate-ping absolute inline-flex w-full h-full rounded-full opacity-75" style={{ background: "var(--color-success)" }} />
                    <span className="relative inline-flex w-2 h-2 rounded-full" style={{ background: "var(--color-success)" }} />
                  </span>
                  <span>{t("chat.thinking", { time: formatElapsed(elapsed) })}</span>
                </div>

                {/* 思考过程（可折叠） */}
                {reasoning && (
                  <details className="text-xs text-muted px-0.5 mb-1 group">
                    <summary className="cursor-pointer hover:text-content transition-colors select-none">{t("chat.thinkingProcess")}</summary>
                    <div className="mt-1.5 px-3 py-2 rounded-lg whitespace-pre-wrap leading-relaxed"
                      style={{ background: "var(--bg-tertiary)", border: "1px solid var(--border-light)" }}
                    >
                      {reasoning}
                    </div>
                  </details>
                )}

                {/* 工具调用卡片 */}
                {toolAnnotations.length > 0 && (
                  <div className="flex flex-col gap-1.5 px-0.5">
                    {toolAnnotations.map((a, i) => (
                      <div
                        key={`${i}:${a.label}`}
                        className="flex items-center gap-2.5 px-3 py-1.5 rounded-lg text-xs"
                        style={{
                          background: a.type === "call"
                            ? "var(--bg-tertiary)"
                            : a.success === false
                              ? "var(--color-danger-light)"
                              : "var(--color-success-light)",
                          border: "1px solid var(--border-light)",
                        }}
                      >
                        <span className="text-sm shrink-0">
                          {a.type === "call" ? "▶" : a.success === false ? "✗" : "✓"}
                        </span>
                        <span className="font-mono text-content font-medium">{a.label}</span>
                        {a.type === "call" && (
                          <span className="text-xs text-muted ml-auto">
                            <span className="inline-block w-3 h-3 border-2 border-current border-t-transparent rounded-full animate-spin" />
                          </span>
                        )}
                        {a.type === "result" && a.success === false && (
                          <span className="text-xs ml-auto" style={{ color: "var(--color-danger)" }}>{t("chat.streaming.failed")}</span>
                        )}
                        {a.type === "result" && a.success !== false && (
                          <span className="text-xs ml-auto" style={{ color: "var(--color-success)" }}>{t("chat.streaming.done")}</span>
                        )}
                      </div>
                    ))}
                  </div>
                )}

                {/* 流式输出：流式期间渲染纯文本（rAF 合帧后的快照），
                    流结束后消息落库由 MessageBubble 一次性 renderMarkdown */}
                {currentAssistant && (
                  <div className="flex items-start gap-2.5 px-1 animate-slideUp">
                    <div className="w-8 h-8 rounded-full flex items-center justify-center shrink-0 mt-0.5 text-xs font-bold shadow-sm"
                      style={{
                        background: "linear-gradient(135deg, var(--color-primary), var(--color-primary-light))",
                        color: "#fff",
                        border: "1px solid var(--color-primary)",
                      }}
                    >
                      AI
                    </div>
                    <div className="rounded-2xl rounded-tl-sm px-4 py-2.5 max-w-[78%] text-content"
                      style={{
                        background: "var(--bg-surface)",
                        border: "1px solid var(--border-light)",
                        boxShadow: "var(--shadow-sm)",
                      }}
                    >
                      <div className="md-content max-w-none whitespace-pre-wrap break-words text-sm leading-relaxed">
                        {currentAssistant}
                        <span className="inline-block w-1.5 h-4 ml-0.5 align-middle animate-pulse rounded-sm" style={{ background: "var(--color-primary)" }} />
                      </div>
                    </div>
                  </div>
                )}
              </div>
            )}

            {messages.length === 0 && !streaming && (
              <div className="flex items-center justify-center h-full text-muted text-sm">
                <div className="text-center space-y-2">
                  <div
                    className="w-14 h-14 rounded-full mx-auto flex items-center justify-center text-white font-bold text-2xl shadow-md"
                    style={{
                      background: "linear-gradient(135deg, var(--color-primary), color-mix(in srgb, var(--color-primary) 70%, #fff 30%))",
                    }}
                  >
                    D
                  </div>
                  <div className="text-content-2">{t("chat.empty")}</div>
                </div>
              </div>
            )}
      </div>

      {pendingQueue.length > 0 && (
        <section className="max-h-32 overflow-y-auto border-t border-border bg-surface-2 px-3 py-2" aria-label={t("chat.queue.ariaLabel")}>
          <div className="mb-1.5 flex items-center justify-between text-[10px] text-muted">
            <span>{t("chat.queue.count", { count: pendingQueue.length })}</span>
            <span>{t("chat.queue.afterCurrent")}</span>
          </div>
          {pendingQueue.map((message, index) => (
            <div key={`${index}:${message.slice(0, 16)}`} className="flex min-h-8 items-center gap-2 border-t border-border/60 py-1 text-xs first:border-t-0">
              <Icon name="clock" size={13} className="shrink-0 text-muted" />
              <span className="min-w-0 flex-1 truncate text-content-2">{message}</span>
              <button
                type="button"
                onClick={() => removeFromQueue(index)}
                className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-danger"
                aria-label={t("chat.queue.remove", { index: index + 1 })}
                title={t("chat.queue.removeTitle")}
              >
                <Icon name="close" size={13} />
              </button>
            </div>
          ))}
        </section>
      )}

      <InputArea
        onSend={handleSend}
        onStop={stop}
        streaming={streaming}
        queuedCount={pendingQueue.length}
      />
    </div>
  );
});
