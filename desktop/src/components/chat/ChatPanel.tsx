import { useRef, useEffect, useState, forwardRef, useImperativeHandle } from "react";
import { useTranslation } from "react-i18next";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { ContextPicker } from "./ContextPicker";
import { Icon } from "../common/Icons";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import { renderMarkdown } from "../../lib/markdown";

interface ChatPanelProps {
  onSendReady?: (send: (msg: string) => void) => void;
}

export const ChatPanel = forwardRef<{ send: (msg: string) => void }, ChatPanelProps>(
  function ChatPanel({ onSendReady }, ref) {
  const {
    messages,
    streaming,
    historyLoading,
    currentAssistant,
    reasoning,
    toolAnnotations,
    elapsed,
    formatElapsed,
    send,
    stop,
  } = useChat();
  const { t } = useTranslation();

  const chatRef = useRef<HTMLDivElement>(null);
  const shouldFollowOutputRef = useRef(true);
  const [showContextPicker, setShowContextPicker] = useState(false);
  const [contextFiles, setContextFiles] = useState<string[]>([]);

  // Expose send function to parent
  useImperativeHandle(ref, () => ({ send: (msg: string) => send(msg, []) }), [send]);

  // Notify parent that send is ready
  useEffect(() => {
    onSendReady?.(send);
  }, [send, onSendReady]);

  const scrollToBottom = () => {
    setTimeout(() => {
      if (chatRef.current && shouldFollowOutputRef.current) {
        chatRef.current.scrollTop = chatRef.current.scrollHeight;
      }
    }, 10);
  };

  const handleChatScroll = () => {
    const el = chatRef.current;
    if (!el) return;
    shouldFollowOutputRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
  };

  useEffect(() => {
    scrollToBottom();
  }, [messages, currentAssistant, toolAnnotations]);

  const handleContextSelect = (path: string) => {
    setContextFiles((prev) => (prev.includes(path) ? prev : [...prev, path]));
  };

  const handleSend = (text: string) => {
    shouldFollowOutputRef.current = true;
    send(text, contextFiles);
    setContextFiles([]);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full relative">
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="chat" size={16} className="text-primary" />
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">{t("chat.title")}</span>
      </div>

      {contextFiles.length > 0 && (
        <div className="flex flex-wrap gap-1 px-3 py-1.5 bg-surface-2 border-b border-border">
          {contextFiles.map((f) => {
            const name = f.split("/").pop() || f;
            return (
              <span
                key={f}
                className="flex items-center gap-1 text-xs px-2 py-0.5 rounded"
                style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}
              >
                {name}
                <button
                  onClick={() => setContextFiles((prev) => prev.filter((x) => x !== f))}
                  aria-label={t("common.delete")}
                >
                  <Icon name="close" size={12} />
                </button>
              </span>
            );
          })}
        </div>
      )}

      <div ref={chatRef} onScroll={handleChatScroll} className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
        {historyLoading ? (
          <LoadingSkeleton message={t("chat.loadingHistory")} />
        ) : (
          <>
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
                        key={i}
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

                {/* 流式输出 */}
                {currentAssistant && (
                  <div className="flex items-start gap-2 px-0.5 animate-slideUp">
                    <div className="w-7 h-7 rounded-full flex items-center justify-center shrink-0 mt-0.5 text-xs font-bold"
                      style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}
                    >
                      AI
                    </div>
                    <div className="rounded-xl px-4 py-3 max-w-[80%] text-content"
                      style={{ background: "var(--bg-surface)", border: "1px solid var(--border-light)", boxShadow: "var(--shadow-sm)" }}
                    >
                      <div
                        className="md-content max-w-none"
                        dangerouslySetInnerHTML={{ __html: renderMarkdown(currentAssistant) }}
                      />
                      <span className="inline-block w-1.5 h-4 ml-0.5 animate-pulse" style={{ background: "var(--color-primary)" }} />
                    </div>
                  </div>
                )}
              </div>
            )}

            {messages.length === 0 && !streaming && (
              <div className="flex items-center justify-center h-full text-muted text-sm">
                <div className="text-center space-y-2">
                  <div
                    className="w-12 h-12 rounded-full mx-auto flex items-center justify-center text-white font-bold text-xl"
                    style={{ background: "var(--color-primary)" }}
                  >
                    D
                  </div>
                  <div>{t("chat.empty")}</div>
                </div>
              </div>
            )}
          </>
        )}
      </div>

      {showContextPicker && (
        <ContextPicker
          onSelect={handleContextSelect}
          onClose={() => setShowContextPicker(false)}
        />
      )}

      <InputArea
        onSend={handleSend}
        onStop={stop}
        onContextOpen={() => setShowContextPicker(true)}
        streaming={streaming}
      />
    </div>
  );
});
