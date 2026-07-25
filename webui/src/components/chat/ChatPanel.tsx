import { useRef, useEffect } from "react";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { Icon } from "../common/Icons";

export function ChatPanel({ sessionId, onNewSession }: { sessionId: string; onNewSession: () => void }) {
  const {
    messages,
    streaming,
    streamingContent,
    toolAnnotations,
    reasoning,
    elapsed,
    formatElapsed,
    send,
    stop,
  } = useChat(sessionId);

  const chatRef = useRef<HTMLDivElement>(null);

  // Auto-scroll when content grows. We watch the last message's content
  // length (cheap scalar) plus the streaming text length — both grow
  // monotonically during a stream. Using `scrollIntoView` with smooth
  // behavior replaces the previous `setTimeout(..., 0)` polling loop.
  const lastMessage = messages[messages.length - 1];
  const lastContentLen = lastMessage?.content.length ?? 0;
  useEffect(() => {
    if (!chatRef.current) return;
    chatRef.current.scrollTo({
      top: chatRef.current.scrollHeight,
      behavior: "smooth",
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lastContentLen, streamingContent.length, toolAnnotations.length, reasoning.length]);

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full">
      {/* Panel header */}
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="chat" size={16} className="text-primary" />
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">
          AI Chat
        </span>
        <button
          onClick={onNewSession}
          className="ml-auto text-xs px-2 py-0.5 rounded border border-border text-muted hover:text-content hover:border-primary transition-colors"
          title="新建会话"
        >
          + 新会话
        </button>
      </div>

      {/* Messages */}
      <div ref={chatRef} className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
        {messages.map((msg) => (
          <MessageBubble key={msg.id} message={msg} />
        ))}

        {streaming && (
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2 text-xs text-muted px-1">
              <span
                className="inline-block w-2 h-2 rounded-full animate-pulse"
                style={{ background: "var(--color-success)" }}
              />
              <span>思考中 {formatElapsed(elapsed)}</span>
            </div>
            {toolAnnotations.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {toolAnnotations.map((a, i) => (
                  <span
                    key={i}
                    className="text-xs px-2 py-0.5 rounded font-mono"
                    style={{
                      color: a.type === "result" && !a.success ? "var(--color-danger)" : "var(--color-success)",
                      background: a.type === "result" && !a.success ? "rgba(220,53,69,0.15)" : "rgba(40,167,69,0.15)",
                    }}
                  >
                    {a.type === "call" ? "▶" : a.success === false ? "✗" : "✓"} {a.label}
                  </span>
                ))}
              </div>
            )}
            {streaming && reasoning && (
              <details className="text-xs text-muted px-1 mb-1">
                <summary className="cursor-pointer hover:text-content">思考过程</summary>
                <div className="mt-1 px-2 py-1 bg-surface-2 rounded text-muted whitespace-pre-wrap">{reasoning}</div>
              </details>
            )}
            {streamingContent && (
              <div className="rounded-lg px-4 py-3 max-w-[80%] self-start bg-surface-2">
                {/* During streaming: render escaped plain text, NOT markdown.
                    Markdown parsing is deferred to stream completion
                    (when the message becomes a finalized `Message` and is
                    rendered by <MessageBubble>). This eliminates the O(N²)
                    re-parse on every delta and the markdown-XSS window
                    during partial streams. */}
                <div className="md-content max-w-none text-content whitespace-pre-wrap break-words">
                  {streamingContent}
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
              <div>发送消息开始对话</div>
            </div>
          </div>
        )}
      </div>

      <InputArea onSend={send} onStop={stop} streaming={streaming} />
    </div>
  );
}
