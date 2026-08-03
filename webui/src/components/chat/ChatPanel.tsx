import { useRef, useEffect } from "react";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { Icon } from "../common/Icons";
import type { AppMode } from "../../types";

interface Props {
  sessionId: string;
  onNewSession: () => void;
  mode: AppMode;
  hasSidebar: boolean;
  draftRequest?: { id: number; text: string } | null;
}

const EXAMPLE_PROMPTS = [
  { icon: "search", label: "Explain this project", text: "Explain the structure and architecture of this project." },
  { icon: "play", label: "Add a feature", text: "Add a new REST API endpoint for listing user sessions." },
  { icon: "tools", label: "Fix a bug", text: "The login form isn't working. Help me debug it." },
  { icon: "skills", label: "Review code", text: "Review the last changes for security and performance issues." },
] as const;

export function ChatPanel({ sessionId, onNewSession, mode, draftRequest }: Props) {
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

  const lastContentLen = messages[messages.length - 1]?.content.length ?? 0;
  useEffect(() => {
    if (!chatRef.current) return;
    chatRef.current.scrollTo({ top: chatRef.current.scrollHeight, behavior: "smooth" });
  }, [lastContentLen, streamingContent.length, toolAnnotations.length, reasoning.length]);

  const handleExample = (text: string) => {
    send(text);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full">
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border-1 shrink-0">
        <Icon name="chat" size={16} className="text-brand" />
        <span className="text-xs font-semibold uppercase tracking-wide text-content-3">AI Chat</span>
        <span className={`text-xs px-1.5 py-0.5 rounded font-medium ${
          mode === "build"
            ? "bg-success/15 text-success"
            : "bg-warning/15 text-warning"
        }`}>
          {mode === "build" ? "Build" : "Plan"}
        </span>
        <button
          onClick={onNewSession}
          className="ml-auto text-xs px-2 py-0.5 rounded border border-border-1 text-content-4 hover:text-content hover:border-brand transition-colors"
          title="New session (Ctrl+N)"
        >
          + New
        </button>
      </div>

      <div ref={chatRef} className="flex-1 overflow-y-auto px-4 py-3 space-y-3" aria-live="polite">
        {messages.map((msg) => (
          <MessageBubble key={msg.id} message={msg} />
        ))}

        {streaming && (
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2 text-xs text-content-4 px-1">
              <span
                className="inline-block w-2 h-2 rounded-full animate-pulse"
                style={{ background: "var(--color-success)" }}
              />
              <span>Thinking · {formatElapsed(elapsed)}</span>
            </div>
            {toolAnnotations.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {toolAnnotations.map((a, i) => (
                  <span
                    key={i}
                    className="text-xs px-2 py-0.5 rounded font-mono"
                    style={{
                      color: a.type === "result" && !a.success ? "var(--color-danger)" : "var(--color-success)",
                      background: a.type === "result" && !a.success
                        ? "rgba(220,53,69,0.15)"
                        : "rgba(40,167,69,0.15)",
                    }}
                  >
                    {a.type === "call" ? "▶" : a.success === false ? "✗" : "✓"} {a.label}
                  </span>
                ))}
              </div>
            )}
            {streaming && reasoning && (
              <details className="text-xs text-content-4 px-1 mb-1">
                <summary className="cursor-pointer hover:text-content-2">Reasoning</summary>
                <div className="mt-1 px-2 py-1 bg-surface-2 rounded text-content-3 whitespace-pre-wrap">
                  {reasoning}
                </div>
              </details>
            )}
            {streamingContent && (
              <div className="rounded-lg px-4 py-3 max-w-[80%] self-start bg-surface-2">
                <div className="md-content max-w-none text-content whitespace-pre-wrap break-words">
                  {streamingContent}
                </div>
              </div>
            )}
          </div>
        )}

        {messages.length === 0 && !streaming && (
          <div className="flex flex-col items-center justify-center h-full text-content-4 text-sm gap-6">
            <div className="text-center space-y-3">
              <div
                className="w-14 h-14 rounded-xl mx-auto flex items-center justify-center text-white font-bold text-2xl"
                style={{ background: "var(--color-brand)" }}
              >
                D
              </div>
              <div className="space-y-1">
                <div className="text-content-2 font-semibold text-base">DTCloud Code Agent</div>
                <div className="text-content-4 text-xs">AI-powered coding assistant for DTCloud ERP</div>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-2 w-full max-w-lg">
              {EXAMPLE_PROMPTS.map((p) => (
                <button
                  key={p.label}
                  onClick={() => handleExample(p.text)}
                  disabled={!sessionId}
                  className="flex items-center gap-3 px-4 py-3 rounded-lg border border-border-1 bg-surface hover:bg-surface-2 hover:border-border-2 transition-colors text-left group disabled:opacity-50"
                >
                  <span className="w-8 h-8 rounded-md flex items-center justify-center bg-brand-subtle group-hover:bg-brand-light transition-colors">
                    <Icon name={p.icon} size={16} className="text-brand" />
                  </span>
                  <div>
                    <div className="text-sm text-content font-medium">{p.label}</div>
                    <div className="text-xs text-content-4 mt-0.5">{p.text}</div>
                  </div>
                </button>
              ))}
            </div>

            <div className="text-center text-xs text-content-4 space-y-1">
              <p>Try an example above or type a message to get started.</p>
              <p>Ctrl+B Toggle sidebar · Ctrl+J Terminal · Ctrl+P Commands</p>
            </div>
          </div>
        )}
      </div>

      <InputArea onSend={send} onStop={stop} streaming={streaming} draftRequest={draftRequest} />
    </div>
  );
}
