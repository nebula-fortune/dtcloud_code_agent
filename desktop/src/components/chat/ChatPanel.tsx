import { useRef, useEffect, useState, forwardRef, useImperativeHandle } from "react";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { ContextPicker } from "./ContextPicker";
import { Icon } from "../common/Icons";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import { renderMarkdown } from "../../lib/markdown";

interface ChatPanelProps {
  pendingMessage?: string | null;
  onSendReady?: (send: (msg: string) => void) => void;
}

export const ChatPanel = forwardRef<{ send: (msg: string) => void }, ChatPanelProps>(
  function ChatPanel({ pendingMessage, onSendReady }, ref) {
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

  const chatRef = useRef<HTMLDivElement>(null);
  const [showContextPicker, setShowContextPicker] = useState(false);
  const [contextFiles, setContextFiles] = useState<string[]>([]);

  // Expose send function to parent
  useImperativeHandle(ref, () => ({ send: (msg: string) => send(msg, []) }), [send]);

  // Notify parent that send is ready
  useEffect(() => {
    onSendReady?.(send);
  }, [send, onSendReady]);

  // Auto-send pending message from browser errors
  useEffect(() => {
    if (pendingMessage) {
      send(pendingMessage, []);
      // 清除 pendingMessage 防止重复发送
      // 由父组件在 onSendToChat 回调中重置
    }
  }, [pendingMessage]);

  const scrollToBottom = () => {
    setTimeout(() => {
      if (chatRef.current) {
        chatRef.current.scrollTop = chatRef.current.scrollHeight;
      }
    }, 10);
  };

  useEffect(() => {
    scrollToBottom();
  }, [messages, currentAssistant, toolAnnotations]);

  const handleContextSelect = (path: string) => {
    setContextFiles((prev) => [...prev, path]);
  };

  const handleSend = (text: string) => {
    send(text, contextFiles);
    setContextFiles([]);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full relative">
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="chat" size={16} className="text-primary" />
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">AI 对话</span>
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
                <button onClick={() => setContextFiles((prev) => prev.filter((x) => x !== f))}>
                  <Icon name="close" size={12} />
                </button>
              </span>
            );
          })}
        </div>
      )}

      <div ref={chatRef} className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
        {historyLoading ? (
          <LoadingSkeleton message="加载历史记录..." />
        ) : (
          <>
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
                {reasoning && (
                  <details className="text-xs text-muted px-1 mb-1">
                    <summary className="cursor-pointer hover:text-content">思考过程</summary>
                    <div className="mt-1 px-2 py-1 bg-surface-2 rounded text-muted whitespace-pre-wrap">
                      {reasoning}
                    </div>
                  </details>
                )}
                {toolAnnotations.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {toolAnnotations.map((a, i) => (
                      <span
                        key={i}
                        className="text-xs px-2 py-0.5 rounded font-mono"
                        style={{
                          color: a.type === "result" && !a.success ? "var(--color-danger)" : "var(--color-success)",
                          background:
                            a.type === "result" && !a.success
                              ? "rgba(220,53,69,0.15)"
                              : "rgba(40,167,69,0.15)",
                        }}
                      >
                        {a.type === "call" ? "▶" : a.success === false ? "✗" : "✓"} {a.label}
                      </span>
                    ))}
                  </div>
                )}
                {currentAssistant && (
                  <div className="rounded-lg px-4 py-3 max-w-[80%] self-start bg-surface-2">
                    <div
                      className="md-content max-w-none text-content"
                      dangerouslySetInnerHTML={{ __html: renderMarkdown(currentAssistant) }}
                    />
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
                  <div>发送消息开始对话（输入 # 引用文件）</div>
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

      <InputArea onSend={handleSend} onStop={stop} streaming={streaming} />
    </div>
  );
});
