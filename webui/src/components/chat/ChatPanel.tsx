import { useRef, useEffect, useLayoutEffect, useState, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { useMessageWindow } from "@dtcloud/shared-ui/hooks/useMessageWindow";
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
  { icon: "search", key: "understand" },
  { icon: "play", key: "build" },
  { icon: "tools", key: "debug" },
  { icon: "skills", key: "review" },
] as const;

export function ChatPanel({ sessionId, onNewSession, onSessionBranched, draftRequest, connected }: Props) {
  const { t } = useTranslation();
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
  const historyAnchorRef = useRef<{ height: number; top: number } | null>(null);
  const [followOutput, setFollowOutput] = useState(true);
  const [branchingSeq, setBranchingSeq] = useState<number | null>(null);
  const [branchError, setBranchError] = useState<string | null>(null);
  const {
    visibleMessages,
    windowStart,
    hiddenBefore,
    hiddenAfter,
    earlierCount,
    newerCount,
    showEarlier,
    showLater,
    showLatest,
  } = useMessageWindow(messages);

  const handleBranch = useCallback(async (seq: number) => {
    if (!sessionId || branchingSeq !== null) return;
    setBranchingSeq(seq);
    setBranchError(null);
    try {
      const branchedSessionId = await branchSession(sessionId, seq);
      onSessionBranched?.(branchedSessionId);
    } catch (error) {
      setBranchError(error instanceof Error ? error.message : t("chat.branchError"));
    } finally {
      setBranchingSeq(null);
    }
  }, [branchingSeq, onSessionBranched, sessionId, t]);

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

  useLayoutEffect(() => {
    const anchor = historyAnchorRef.current;
    const element = chatRef.current;
    if (!anchor || !element) return;
    element.scrollTop = anchor.top + element.scrollHeight - anchor.height;
    historyAnchorRef.current = null;
  }, [windowStart]);

  const handleShowEarlier = () => {
    const element = chatRef.current;
    if (element) historyAnchorRef.current = { height: element.scrollHeight, top: element.scrollTop };
    showEarlier();
  };

  const handleExample = (text: string) => {
    send(text);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full">
      <div className="chat-toolbar flex h-11 shrink-0 items-center gap-2 border-b border-border-1 bg-surface px-4">
        <span className={`h-2 w-2 rounded-full ${connected ? "bg-success" : "bg-danger"}`} aria-hidden="true" />
        <div className="min-w-0">
          <div className="text-xs font-semibold text-content-1">{t("chat.title")}</div>
          <div className="text-[10px] text-content-4">{t(connected ? "chat.ready" : "chat.unavailable")}</div>
        </div>
        <button
          onClick={onNewSession}
          className="ml-auto flex h-8 items-center gap-1.5 rounded-md border border-border-1 px-2.5 text-xs font-medium text-content-2 transition-colors hover:bg-surface-2 hover:text-content-1"
          title={t("chat.newSession")}
        >
          <Icon name="chat" size={13} />
          {t("chat.new")}
        </button>
      </div>

      {branchError && (
        <div className="branch-error" role="alert">
          <span className="min-w-0 flex-1 truncate">{branchError}</span>
          <button type="button" onClick={() => setBranchError(null)} aria-label={t("chat.closeBranchError")}>
            <Icon name="close" size={12} />
          </button>
        </div>
      )}

      <div ref={chatRef} onScroll={handleScroll} className="relative flex-1 overflow-y-auto bg-base" aria-live="polite" role="log">
        {hiddenBefore > 0 && (
          <button type="button" onClick={handleShowEarlier} className="mx-auto block px-4 py-2 text-xs text-brand hover:underline">
            {t("chat.showEarlier", { count: earlierCount })}
          </button>
        )}
        {visibleMessages.map((msg) => (
          <MessageBubble
            key={msg.id}
            message={msg}
            onBranch={msg.seq !== undefined && msg.branchable !== false ? handleBranch : undefined}
            branching={branchingSeq === msg.seq}
          />
        ))}
        {hiddenAfter > 0 && (
          <div className="flex justify-center gap-4 px-4 py-2 text-xs">
            <button type="button" onClick={showLater} className="text-brand hover:underline">
              {t("chat.showNewer", { count: newerCount })}
            </button>
            <button type="button" onClick={showLatest} className="text-content-3 hover:text-content-1">
              {t("chat.showLatest")}
            </button>
          </div>
        )}

        {turnStatus !== null && (
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-2 px-4 py-4">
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
                    ? t("chat.thinking", { time: formatElapsed(elapsed) })
                    : `${t(`chat.${turnStatus === "completed" ? "completed" : turnStatus === "cancelled" ? "cancelled" : "failed"}`)} · ${formatElapsed(elapsed)}`}
              </span>
              {turnStatus === "failed" && (
                <button
                  type="button"
                  onClick={retryLastTurn}
                  className="ml-auto inline-flex items-center gap-1 rounded border border-border-1 px-2 py-1 text-content-3 hover:border-brand hover:text-content"
                  aria-label={t("chat.retryTurn")}
                  title={t("chat.retryTurn")}
                >
                  <Icon name="refresh" size={12} />
                  {t("chat.retry")}
                </button>
              )}
            </div>
            {toolAnnotations.length > 0 && (
              <details className="tool-timeline" open={toolAnnotations.some((item) => item.success === false)}>
                <summary>
                  <Icon name="tools" size={14} />
                  {t("chat.toolsRun", { count: toolAnnotations.length })}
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
                      <span>{t(a.type === "call" ? "chat.running" : a.success === false ? "chat.toolFailed" : "chat.done")}</span>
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
                  {t("chat.summary")}
                  <span className="ml-auto font-mono text-xs">
                    {t("chat.summaryStats", {
                      files: turnSummary.files_changed.length,
                      commands: turnSummary.commands.length,
                      tests: turnSummary.commands.filter((command) => command.is_test).length,
                      tokens: turnSummary.prompt_tokens + turnSummary.completion_tokens,
                    })}
                  </span>
                </summary>
                <div className="tool-timeline-list px-2 py-2 space-y-2">
                  {turnSummary.files_changed.length > 0 && (
                    <div>
                      <div className="mb-1 text-content-4">{t("chat.changedFiles")}</div>
                      {turnSummary.files_changed.map((path) => (
                        <div key={path} className="truncate font-mono text-content-2" title={path}>{path}</div>
                      ))}
                    </div>
                  )}
                  {turnSummary.commands.length > 0 && (
                    <div>
                      <div className="mb-1 text-content-4">{t("chat.commandsRun")}</div>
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
                <summary className="cursor-pointer hover:text-content-2">{t("chat.reasoning")}</summary>
                <div className="mt-1 px-2 py-1 bg-surface-2 rounded text-content-3 whitespace-pre-wrap">
                  {reasoning}
                </div>
              </details>
            )}
            {streamingContent && (
              <div className="border-l-2 border-brand pl-4">
                <div className="mb-2 text-[11px] font-semibold text-content-3">{t("chat.agent")}</div>
                <div className="md-content max-w-none whitespace-pre-wrap break-words text-content-2">
                  {streamingContent}
                </div>
              </div>
            )}
          </div>
        )}

        {messages.length === 0 && !streaming && (
          <div className="chat-launchpad flex h-full items-center justify-center px-6 py-10 text-sm text-content-3">
            <div className="w-full max-w-2xl">
              <div className="mb-8 flex items-center gap-4">
                <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-md bg-brand text-base font-bold text-white">
                D
                </div>
                <div>
                  <div className="text-lg font-semibold text-content-1">{t("chat.workspace")}</div>
                  <div className="mt-1 text-sm text-content-3">{t("chat.workspaceHint")}</div>
                </div>
              </div>

              <div className="prompt-grid grid grid-cols-2 border-y border-border-1">
              {EXAMPLE_PROMPTS.map((p) => {
                const label = t(`chat.examples.${p.key}.label`);
                const text = t(`chat.examples.${p.key}.text`);
                return (
                <button
                  key={p.key}
                  onClick={() => handleExample(text)}
                  disabled={!connected}
                  className="group flex min-h-16 w-full items-center gap-3 border-b border-border-1 px-3 py-2 text-left text-content-2 transition-colors odd:border-r hover:bg-surface-2 hover:text-content-1 disabled:opacity-50"
                >
                  <Icon name={p.icon} size={16} className="shrink-0 text-content-3 group-hover:text-brand" />
                  <div className="min-w-0 flex-1">
                    <div className="text-sm font-medium">{label}</div>
                    <div className="prompt-description mt-0.5 line-clamp-2 text-xs leading-5 text-content-3">{text}</div>
                  </div>
                  <Icon name="chevronRight" size={14} className="shrink-0 opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100" />
                </button>
                );
              })}
              </div>
            </div>
          </div>
        )}
      </div>
      {!followOutput && (
        <button type="button" className="scroll-to-bottom" onClick={scrollToBottom}>
          <Icon name="chevronDown" size={15} />
          {t("chat.latest")}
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
        <div className="queued-messages" aria-label={t("chat.queueLabel")}>
          <div className="queued-messages-header">
            <span>{t("chat.queued", { count: pendingQueue.length })}</span>
            <span className="queued-messages-hint">{t("chat.queueHint")}</span>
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
                  aria-label={t("chat.removeQueue", { index: i + 1 })}
                  title={t("chat.remove")}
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
