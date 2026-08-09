import { useRef, useEffect, useState, useCallback } from "react";
import { useChat } from "../../hooks/useChat";
import { branchSession } from "../../lib/api";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { Icon } from "../common/Icons";

interface Props {
  sessionId: string;
  onNewSession: () => void;
  onSessionBranched?: (sessionId: string) => void;
  draftRequest?: { id: number; text: string } | null;
  connected: boolean;
}

const EXAMPLE_PROMPTS = [
  { icon: "search", label: "了解项目", text: "分析这个项目的结构、技术栈和核心模块。" },
  { icon: "play", label: "开发功能", text: "根据现有代码风格实现一个新功能，并补充必要测试。" },
  { icon: "tools", label: "排查问题", text: "检查当前项目中可能导致运行失败的问题并定位原因。" },
  { icon: "skills", label: "审查代码", text: "审查最近的代码改动，重点检查缺陷、安全和性能风险。" },
] as const;

export function ChatPanel({ sessionId, onNewSession, onSessionBranched, draftRequest, connected }: Props) {
  const {
    messages,
    turnStatus,
    streaming,
    streamingContent,
    toolAnnotations,
    turnSummary,
    activeTool,
    reasoning,
    elapsed,
    formatElapsed,
    pendingQueue,
    removeFromQueue,
    retryLastTurn,
    send,
    stop,
  } = useChat(sessionId);

  const chatRef = useRef<HTMLDivElement>(null);
  const [followOutput, setFollowOutput] = useState(true);
  const [branchingSeq, setBranchingSeq] = useState<number | null>(null);
  const [branchError, setBranchError] = useState<string | null>(null);

  const handleBranch = useCallback(async (seq: number) => {
    if (!sessionId || branchingSeq !== null) return;
    setBranchingSeq(seq);
    setBranchError(null);
    try {
      const branchedSessionId = await branchSession(sessionId, seq);
      onSessionBranched?.(branchedSessionId);
    } catch (error) {
      setBranchError(error instanceof Error ? error.message : "创建会话分支失败");
    } finally {
      setBranchingSeq(null);
    }
  }, [branchingSeq, onSessionBranched, sessionId]);

  const lastContentLen = messages[messages.length - 1]?.content.length ?? 0;
  useEffect(() => {
    if (!chatRef.current || !followOutput) return;
    chatRef.current.scrollTo({ top: chatRef.current.scrollHeight, behavior: "smooth" });
  }, [lastContentLen, streamingContent.length, toolAnnotations.length, reasoning.length, followOutput]);

  const handleScroll = () => {
    const el = chatRef.current;
    if (!el) return;
    setFollowOutput(el.scrollHeight - el.scrollTop - el.clientHeight < 96);
  };

  const scrollToBottom = () => {
    const el = chatRef.current;
    if (!el) return;
    setFollowOutput(true);
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  const handleExample = (text: string) => {
    send(text);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full">
      <div className="flex items-center gap-2 px-3 h-9 bg-surface-2 border-b border-border-1 shrink-0">
        <Icon name="chat" size={16} className="text-brand" />
        <span className="text-xs font-semibold uppercase tracking-wide text-content-3">AI 对话</span>
        <button
          onClick={onNewSession}
          className="ml-auto text-xs px-2 py-0.5 rounded border border-border-1 text-content-4 hover:text-content hover:border-brand transition-colors"
          title="New session (Ctrl+N)"
        >
          + 新建
        </button>
      </div>

      {branchError && (
        <div className="branch-error" role="alert">
          <span className="min-w-0 flex-1 truncate">{branchError}</span>
          <button type="button" onClick={() => setBranchError(null)} aria-label="关闭分支错误">
            <Icon name="close" size={12} />
          </button>
        </div>
      )}

      <div ref={chatRef} onScroll={handleScroll} className="relative flex-1 overflow-y-auto px-4 py-3 space-y-3" aria-live="polite" role="log">
        {messages.map((msg) => (
          <MessageBubble
            key={msg.id}
            message={msg}
            onBranch={msg.seq !== undefined && msg.branchable !== false ? handleBranch : undefined}
            branching={branchingSeq === msg.seq}
          />
        ))}

        {turnStatus !== null && (
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2 text-xs text-content-4 px-1">
              <span
                className={`inline-block w-2 h-2 rounded-full ${streaming ? "animate-pulse" : ""}`}
                style={{
                  background: turnStatus === "failed"
                    ? "var(--color-danger)"
                    : turnStatus === "cancelled"
                      ? "var(--content-4)"
                      : activeTool ? "var(--color-warning, #f59e0b)" : "var(--color-success)",
                }}
              />
              <span className={activeTool ? "text-content-2" : ""}>
                {streaming && activeTool
                  ? `🔧 ${activeTool.name} · ${formatElapsed(Math.max(0, Math.floor((Date.now() - activeTool.startedAt) / 1000)))}`
                  : streaming
                    ? `思考中 · ${formatElapsed(elapsed)}`
                    : `${turnStatus === "completed" ? "已完成" : turnStatus === "cancelled" ? "已取消" : "执行失败"} · ${formatElapsed(elapsed)}`}
              </span>
              {turnStatus === "failed" && (
                <button
                  type="button"
                  onClick={retryLastTurn}
                  className="ml-auto inline-flex items-center gap-1 rounded border border-border-1 px-2 py-1 text-content-3 hover:border-brand hover:text-content"
                  aria-label="重试上一轮"
                  title="重试上一轮"
                >
                  <Icon name="refresh" size={12} />
                  重试
                </button>
              )}
            </div>
            {toolAnnotations.length > 0 && (
              <details className="tool-timeline" open={toolAnnotations.some((item) => item.success === false)}>
                <summary>
                  <Icon name="tools" size={14} />
                  已执行 {toolAnnotations.length} 个工具
                </summary>
                <div className="tool-timeline-list">
                {toolAnnotations.map((a, i) => {
                  // 实时耗时:call 状态显示自 startedAt 至今;result 显示保存的 durationMs。
                  const liveMs = a.type === "call" && a.startedAt
                    ? Date.now() - a.startedAt
                    : a.durationMs;
                  const durStr = liveMs !== undefined
                    ? liveMs < 1000 ? `${liveMs}ms` : `${(liveMs / 1000).toFixed(1)}s`
                    : null;
                  return (
                    <div
                      key={i}
                      className={`tool-timeline-item ${a.type === "call" ? "running" : a.success === false ? "failed" : "done"}`}
                    >
                      <Icon name={a.type === "call" ? "loading" : a.success === false ? "error" : "check"} size={13} />
                      <span className="font-mono">{a.label}</span>
                      <span>{a.type === "call" ? "运行中" : a.success === false ? "失败" : "完成"}</span>
                      {durStr && (
                        <span className="ml-auto text-content-4 font-mono text-xs">{durStr}</span>
                      )}
                      {a.type === "result" && a.success === false && a.summary && (
                        <div className="col-start-2 col-span-2 break-words text-xs text-danger" role="alert">
                          {a.summary}
                        </div>
                      )}
                    </div>
                  );
                })}
                </div>
              </details>
            )}
            {turnSummary && (
              <details className="tool-timeline">
                <summary>
                  <Icon name="check" size={14} />
                  本轮摘要
                  <span className="ml-auto font-mono text-xs">
                    {turnSummary.files_changed.length} 文件 · {turnSummary.commands.length} 命令 · {turnSummary.commands.filter((command) => command.is_test).length} 测试 · {turnSummary.prompt_tokens + turnSummary.completion_tokens} tokens
                  </span>
                </summary>
                <div className="tool-timeline-list px-2 py-2 space-y-2">
                  {turnSummary.files_changed.length > 0 && (
                    <div>
                      <div className="mb-1 text-content-4">修改文件</div>
                      {turnSummary.files_changed.map((path) => (
                        <div key={path} className="truncate font-mono text-content-2" title={path}>{path}</div>
                      ))}
                    </div>
                  )}
                  {turnSummary.commands.length > 0 && (
                    <div>
                      <div className="mb-1 text-content-4">执行命令</div>
                      {turnSummary.commands.map((command, index) => (
                        <div key={`${index}:${command.command}`} className="grid grid-cols-[14px_minmax(0,1fr)] items-start gap-1.5 py-0.5">
                          <Icon name={command.success ? "check" : "error"} size={12} className={command.success ? "text-success" : "text-danger"} />
                          <span className="truncate font-mono text-content-2" title={command.command}>
                            {command.is_test ? "TEST" : "$"} {command.command}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </details>
            )}
            {streaming && reasoning && (
              <details className="text-xs text-content-4 px-1 mb-1">
                <summary className="cursor-pointer hover:text-content-2">推理过程</summary>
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
                <div className="text-content-2 font-semibold text-base">DTCloud 编程智能体</div>
                <div className="text-content-4 text-xs">DTCloud 编程智能体小助手</div>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-2 w-full max-w-lg">
              {EXAMPLE_PROMPTS.map((p) => (
                <button
                  key={p.label}
                  onClick={() => handleExample(p.text)}
                  disabled={!connected}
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
              <p>选择一个常用任务，或在下方输入你的需求。</p>
              <p>Ctrl+B 侧栏三态 · Ctrl+N 新会话 · Ctrl+P 命令</p>
            </div>
          </div>
        )}
      </div>
      {!followOutput && (
        <button type="button" className="scroll-to-bottom" onClick={scrollToBottom}>
          <Icon name="chevronDown" size={15} />
          查看最新消息
        </button>
      )}

      <InputArea
        onSend={send}
        onStop={stop}
        streaming={streaming}
        draftRequest={draftRequest}
        connected={connected}
        queuedCount={pendingQueue.length}
      />

      {/* Queued messages preview. Each pill is the user's submission
          captured while a turn was streaming; they drain FIFO into `send`
          once the current turn ends. The X button removes an individual
          item without dispatching it. */}
      {pendingQueue.length > 0 && (
        <div className="queued-messages" aria-label="已排队等待发送的消息">
          <div className="queued-messages-header">
            <span>已排队 · {pendingQueue.length}</span>
            <span className="queued-messages-hint">回答结束后自动发送</span>
          </div>
          <div className="queued-messages-list">
            {pendingQueue.map((text, i) => (
              <div key={`${i}-${text.slice(0, 8)}`} className="queued-message">
                <Icon name="clock" size={13} className="text-content-4 shrink-0" />
                <span className="queued-message-text">{text}</span>
                <button
                  type="button"
                  className="queued-message-remove"
                  onClick={() => removeFromQueue(i)}
                  aria-label={`移除排队消息 ${i + 1}`}
                  title="移除"
                >
                  <Icon name="close" size={13} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
