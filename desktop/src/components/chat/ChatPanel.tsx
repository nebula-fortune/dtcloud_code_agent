import { useRef, useEffect, useLayoutEffect, forwardRef, useImperativeHandle } from "react";
import { useTranslation } from "react-i18next";
import { useMessageWindow } from "@dtcloud/shared-ui/hooks/useMessageWindow";
import { useChat } from "../../hooks/useChat";
import { MessageBubble } from "./MessageBubble";
import { InputArea } from "./InputArea";
import { Icon } from "../common/Icons";
import type { AppMode } from "../../types";

interface ChatPanelProps {
  onSendReady?: (send: (msg: string) => void) => void;
  onOpenChangeView?: (view: ChangeView, files: string[]) => void;
  mode?: AppMode;
  onModeChange?: (mode: AppMode) => void;
}

export type ChangeView = "diff" | "review" | "git";

function formatToolDuration(durationMs: number): string {
  if (durationMs < 1000) return `${durationMs} ms`;
  if (durationMs < 10_000) return `${(durationMs / 1000).toFixed(1)} s`;
  return `${Math.round(durationMs / 1000)} s`;
}

export const ChatPanel = forwardRef<{ send: (msg: string) => void }, ChatPanelProps>(
  function ChatPanel({ onSendReady, onOpenChangeView, mode = "build", onModeChange }, ref) {
  const {
    messages,
    turnStatus,
    streaming,
    currentAssistant,
    reasoning,
    toolAnnotations,
    turnSummary,
    planArtifact,
    elapsed,
    formatElapsed,
    pendingQueue,
    removeFromQueue,
    retryLastTurn,
    applyPlan,
    send,
    stop,
  } = useChat(mode, onModeChange);
  const { t } = useTranslation();

  const chatRef = useRef<HTMLDivElement>(null);
  const shouldFollowOutputRef = useRef(true);
  const historyAnchorRef = useRef<{ height: number; top: number } | null>(null);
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

  const handleSend = (text: string) => {
    shouldFollowOutputRef.current = true;
    send(text);
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full relative">
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-border bg-surface px-3">
        <span className="h-2 w-2 rounded-full bg-success" aria-hidden="true" />
        <div>
          <div className="text-xs font-semibold text-content">{t("chat.title")}</div>
          <div className="text-[10px] text-muted">{t("chat.ready")}</div>
        </div>
      </div>

      <div ref={chatRef} onScroll={handleChatScroll} className="flex-1 overflow-y-auto bg-surface">
        {hiddenBefore > 0 && (
          <button type="button" onClick={handleShowEarlier} className="mx-auto block px-3 py-2 text-xs text-primary hover:underline">
            {t("chat.history.showEarlier", { count: earlierCount })}
          </button>
        )}
        {visibleMessages.map((msg) => (
          <MessageBubble key={msg.id} message={msg} />
        ))}
        {hiddenAfter > 0 && (
          <div className="flex justify-center gap-3 px-3 py-2 text-xs">
            <button type="button" onClick={showLater} className="text-primary hover:underline">
              {t("chat.history.showNewer", { count: newerCount })}
            </button>
            <button type="button" onClick={showLatest} className="text-muted hover:text-content">
              {t("chat.history.showLatest")}
            </button>
          </div>
        )}

        {planArtifact && (
          <section className="border-b border-border px-3 py-2 text-xs" aria-label={t("chat.plan.handoffAria")}>
            <div className="flex items-start gap-2">
              <Icon name="tasks" size={14} className="mt-0.5 shrink-0 text-primary" />
              <div className="min-w-0 flex-1">
                <div className="font-medium text-content">{t("chat.plan.handoffTitle")}</div>
                <div className="mt-0.5 text-muted">
                  {planArtifact.status === "stale"
                    ? t("chat.plan.stale")
                    : planArtifact.status === "applying"
                      ? t("chat.plan.applying")
                      : planArtifact.status === "applied"
                        ? t("chat.plan.applied")
                      : t("chat.plan.ready")}
                </div>
              </div>
              <button
                type="button"
                onClick={() => void applyPlan()}
                disabled={streaming || planArtifact.status !== "ready"}
                className="inline-flex shrink-0 items-center gap-1 rounded border border-primary px-2 py-1 text-primary hover:bg-primary/10 disabled:cursor-not-allowed disabled:opacity-50"
              >
                <Icon name="play" size={12} />
                {t("chat.plan.apply")}
              </button>
            </div>
            <details className="mt-2 pl-[22px]">
              <summary className="cursor-pointer select-none text-muted hover:text-content">{t("chat.plan.review")}</summary>
              <div className="mt-2 max-h-48 overflow-y-auto whitespace-pre-wrap break-words border-l border-border pl-2 text-content-2">
                {planArtifact.content}
              </div>
            </details>
          </section>
        )}

        {(turnStatus !== null || toolAnnotations.length > 0 || turnSummary !== null) && (
          <div className="flex flex-col gap-2 border-b border-border px-3 py-2">
                {/* 当前 turn 的统一状态；终态保留到下一轮开始。 */}
                {turnStatus && <div className="flex items-center gap-2 text-xs text-muted px-0.5">
                  <span className="relative flex w-2 h-2">
                    {streaming && <span className="animate-ping absolute inline-flex w-full h-full rounded-full opacity-75" style={{ background: "var(--color-success)" }} />}
                    <span className="relative inline-flex w-2 h-2 rounded-full" style={{
                      background: turnStatus === "failed" ? "var(--color-danger)" : turnStatus === "cancelled" ? "var(--text-muted)" : "var(--color-success)",
                    }} />
                  </span>
                  <span>{streaming
                    ? t("chat.thinking", { time: formatElapsed(elapsed) })
                    : t(`chat.turnStatus.${turnStatus}`, { time: formatElapsed(elapsed) })}</span>
                  {turnStatus === "failed" && (
                    <button
                      type="button"
                      onClick={retryLastTurn}
                      className="ml-auto inline-flex items-center gap-1 rounded border border-border px-2 py-1 text-content hover:border-primary hover:text-primary"
                      aria-label={t("chat.retry")}
                      title={t("chat.retry")}
                    >
                      <Icon name="refresh" size={12} />
                      {t("chat.retry")}
                    </button>
                  )}
                  {turnSummary && turnSummary.files_changed.length > 0 && onOpenChangeView && (
                    <button
                      type="button"
                      onClick={() => onOpenChangeView("diff", turnSummary.files_changed)}
                      className="ml-auto inline-flex items-center gap-1 rounded border border-border px-2 py-1 text-content hover:border-primary hover:text-primary"
                    >
                      <Icon name="diff" size={12} />
                      {t("chat.summary.viewChanges")}
                    </button>
                  )}
                </div>}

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

                {/* 单次调用按 id 只占一行，结果到达后原位更新。 */}
                {toolAnnotations.length > 0 && (
                  <details open className="mx-0.5 border-y border-border text-xs">
                    <summary className="flex cursor-pointer select-none items-center gap-2 py-1.5 text-muted hover:text-content">
                      <Icon name="tools" size={13} />
                      <span>{t("chat.streaming.timeline")}</span>
                      <span className="ml-auto tabular-nums">{toolAnnotations.length}</span>
                    </summary>
                    <div className="pb-1">
                      {toolAnnotations.map((annotation) => {
                        const running = annotation.type === "call";
                        const failed = annotation.type === "result" && annotation.success === false;
                        const liveDuration = annotation.startedAt === undefined
                          ? undefined
                          : Math.max(0, Date.now() - annotation.startedAt);
                        const duration = annotation.durationMs ?? (running ? liveDuration : undefined);
                        return (
                          <div key={annotation.id} className="grid grid-cols-[16px_minmax(0,1fr)_auto] gap-x-2 border-l border-border py-1.5 pl-2.5">
                            <Icon
                              name={running ? "loading" : failed ? "error" : "check"}
                              size={13}
                              className={running ? "animate-spin text-muted" : failed ? "text-danger" : "text-success"}
                            />
                            <span className="truncate font-mono font-medium text-content" title={annotation.label}>{annotation.label}</span>
                            <span className="flex items-center gap-2 text-muted">
                              {duration !== undefined && <span className="tabular-nums">{formatToolDuration(duration)}</span>}
                              <span className={failed ? "text-danger" : running ? "" : "text-success"}>
                                {t(running ? "chat.streaming.running" : failed ? "chat.streaming.failed" : "chat.streaming.done")}
                              </span>
                            </span>
                            {failed && annotation.summary && (
                              <div className="col-start-2 col-span-2 mt-0.5 break-words text-danger" role="alert">
                                {annotation.summary}
                              </div>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </details>
                )}

                {turnSummary && (
                  <details className="mx-0.5 border-y border-border text-xs">
                    <summary className="flex cursor-pointer select-none items-center gap-2 py-1.5 text-muted hover:text-content">
                      <Icon name="tasks" size={13} />
                      <span>{t("chat.summary.title")}</span>
                      <span className="ml-auto tabular-nums">
                        {t("chat.summary.overview", {
                          files: turnSummary.files_changed.length,
                          commands: turnSummary.commands.length,
                          tests: turnSummary.commands.filter((command) => command.is_test).length,
                          tokens: turnSummary.prompt_tokens + turnSummary.completion_tokens,
                        })}
                      </span>
                    </summary>
                    <div className="space-y-2 border-t border-border py-2 pl-2.5">
                      {turnSummary.files_changed.length > 0 && onOpenChangeView && (
                        <div className="flex flex-wrap gap-1.5 pr-2">
                          <button
                            type="button"
                            onClick={() => onOpenChangeView("review", turnSummary.files_changed)}
                            className="inline-flex items-center gap-1 rounded border border-border px-2 py-1 text-content hover:border-primary hover:text-primary"
                          >
                            <Icon name="review" size={12} />
                            {t("chat.summary.reviewChanges")}
                          </button>
                          <button
                            type="button"
                            onClick={() => onOpenChangeView("git", turnSummary.files_changed)}
                            className="inline-flex items-center gap-1 rounded border border-border px-2 py-1 text-content hover:border-primary hover:text-primary"
                          >
                            <Icon name="git" size={12} />
                            {t("chat.summary.commitHistory")}
                          </button>
                        </div>
                      )}
                      {turnSummary.files_changed.length > 0 && (
                        <div>
                          <div className="mb-1 text-muted">{t("chat.summary.files")}</div>
                          {turnSummary.files_changed.map((path) => (
                            <div key={path} className="truncate font-mono text-content" title={path}>{path}</div>
                          ))}
                        </div>
                      )}
                      {turnSummary.commands.length > 0 && (
                        <div>
                          <div className="mb-1 text-muted">{t("chat.summary.commands")}</div>
                          {turnSummary.commands.map((command, index) => (
                            <div key={`${index}:${command.command}`} className="grid grid-cols-[14px_minmax(0,1fr)] items-start gap-1.5 py-0.5">
                              <Icon name={command.success ? "check" : "error"} size={12} className={command.success ? "text-success" : "text-danger"} />
                              <span className="truncate font-mono text-content" title={command.command}>
                                {command.is_test ? t("chat.summary.testPrefix") : "$"} {command.command}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </details>
                )}

                {/* 流式输出：流式期间渲染纯文本（rAF 合帧后的快照），
                    流结束后消息落库由 MessageBubble 一次性 renderMarkdown */}
                {currentAssistant && (
                  <div className="chat-message-enter border-b border-border/70 bg-surface px-3 py-3">
                    <div className="mb-2 flex items-center gap-2 text-[11px] font-semibold uppercase tracking-wide text-muted">
                      <span className="grid h-5 min-w-5 place-items-center rounded bg-primary-light px-1 text-[10px] text-primary">AI</span>
                      <span>{t("chat.title")}</span>
                    </div>
                    <div className="min-w-0 pl-7 text-content">
                      <div className="md-content max-w-none whitespace-pre-wrap break-words text-sm leading-relaxed">
                        {currentAssistant}
                        <span className="ml-0.5 inline-block h-4 w-0.5 animate-pulse align-middle bg-primary" />
                      </div>
                    </div>
                  </div>
                )}
              </div>
            )}

            {messages.length === 0 && !streaming && (
              <div className="flex h-full items-center justify-center px-6 py-8 text-sm text-muted">
                <div className="w-full max-w-sm">
                  <div className="mb-5 flex items-center gap-3">
                    <span className="grid h-10 w-10 place-items-center rounded-md bg-primary text-sm font-bold text-white">D</span>
                    <div>
                      <div className="font-semibold text-content">{t("chat.empty")}</div>
                      <div className="mt-0.5 text-xs">{t("chat.emptyHint")}</div>
                    </div>
                  </div>
                  <div className="border-y border-border py-3 text-xs leading-5 text-muted">
                    {t("chat.contextHint")}
                  </div>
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
