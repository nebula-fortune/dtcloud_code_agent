import { Suspense, lazy, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useMessageWindow } from "../../hooks/useMessageWindow";
import type { QueuedMessage } from "../../hooks/useChatCore";
import type { Message, ToolAnnotation } from "../../types/chat";
import type { TurnStatus, TurnSummary } from "../../types/turn";
import { Icon } from "../Icons";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";
import { renderMarkdown } from "../../lib/markdown";
import { MessageBubble } from "./MessageBubble";

// 恢复提示条极少出现（仅会话有 pending 标记时），懒加载以保住
// ChatPanel 分块的 bundle 预算。
const PendingTurnBanner = lazy(() =>
  import("./PendingTurnBanner").then((m) => ({ default: m.PendingTurnBanner })),
);

/** desktop 变更视图类型；webui 不使用。 */
export type ChangeView = "diff" | "review" | "git";

/** 两端 useChat 薄壳返回的公共状态（useChatCore 的产出 + activeTool）。 */
export interface ChatPanelChatState {
  messages: Message[];
  turnStatus: TurnStatus | null;
  streaming: boolean;
  streamingContent: string;
  toolAnnotations: ToolAnnotation[];
  turnSummary: TurnSummary | null;
  activeTool?: { name: string; startedAt: number } | null;
  reasoning: string;
  elapsed: number;
  formatElapsed: (seconds: number) => string;
  pendingQueue: QueuedMessage[];
  removeFromQueue: (index: number) => void;
  retryLastTurn: () => void;
  /** 重新生成最后一个 turn（就地回滚重跑）；传输层不支持时不提供。 */
  regenerateLastTurn?: () => void;
  /** 传输层是否支持重新生成（由 useChatCore 依据 transport.regenerate 给出）。 */
  canRegenerate?: boolean;
  /** 未完成 turn 的恢复提示（有 pending 标记且传输层支持时非空）。 */
  pendingTurn?: import("../../types/chat").PendingTurnInfo | null;
  /** 注入恢复提示消息（REPL /resume 等价物）。 */
  resumePendingTurn?: () => Promise<void>;
}

/** 透传给每条 MessageBubble 的端差异 props（webui 注入分支能力）。 */
export interface MessageBubbleExtras {
  onBranch?: (seq: number) => void;
  branching?: boolean;
}

export interface ChatPanelProps {
  chat: ChatPanelChatState;
  /** 输入区：端侧渲染配置好的共享 InputArea（命令集/文件源/连接态各异）。 */
  input: ReactNode;
  /** 工具栏（webui 含新建会话按钮与连接态；desktop 仅标题）。 */
  toolbar?: ReactNode;
  /** 工具栏下方的横幅（webui 分支错误条）。 */
  banner?: ReactNode;
  /** 消息流之后、turn 状态之前的端特有卡片（desktop plan-artifact 交接）。 */
  planHandoff?: ReactNode;
  /** 空态（webui launchpad + 示例 prompt 网格；desktop 简介块）。 */
  emptyState?: ReactNode;
  /** 每条消息气泡的端差异注入（webui: onBranch/branching）。 */
  bubbleProps?: (message: Message) => MessageBubbleExtras;
  /** desktop：turn 状态行/摘要里的"查看更改/代码审查/提交记录"按钮。 */
  onOpenChangeView?: (view: ChangeView, files: string[]) => void;
  /** 排队消息预览相对输入区的位置（webui 在下方；desktop 在上方）。 */
  queuePreviewPosition?: "above-input" | "below-input";
  /** webui：离底时显示 scroll-to-bottom FAB。 */
  scrollToBottomFab?: boolean;
}

/** 端差异注入前：jsdom 等无滚动实现的环境里 scrollTo 抛错，回退到 scrollTop 赋值。 */
function scrollElementToBottom(el: HTMLDivElement, behavior: ScrollBehavior) {
  try {
    el.scrollTo({ top: el.scrollHeight, behavior });
  } catch {
    el.scrollTop = el.scrollHeight;
  }
}

/** 图片 data URL；队列预览只显示占位符，避免把几 MB base64 铺进气泡。 */
const DATA_URL_PATTERN = /data:[^,]+;base64,[a-z0-9+/=]+/gi;

/// 流式块重建 HTML 的最小间隔：每个增量都 parse+sanitize 会占满主线程，
/// 100ms 既能跟上 token 节奏，又把渲染成本压到每秒 ≤10 次。首帧仍走
/// 纯文本兜底，避免第一段内容出现前留白。
const STREAMING_RENDER_MS = 100;

/** 与 useChatCore 同款的帧调度：无 rAF 的环境（SSR/部分测试环境）退化为宏任务。 */
function scheduleScrollFrame(idRef: { current: number | null }, flush: () => void) {
  if (idRef.current !== null) return;
  if (typeof requestAnimationFrame === "function") {
    idRef.current = requestAnimationFrame(flush);
  } else {
    idRef.current = setTimeout(flush, 16) as unknown as number;
  }
}

function cancelScrollFrame(idRef: { current: number | null }) {
  if (idRef.current === null) return;
  if (typeof cancelAnimationFrame === "function") {
    cancelAnimationFrame(idRef.current);
  } else {
    clearTimeout(idRef.current);
  }
  idRef.current = null;
}

/**
 * 两端共享的聊天面板骨架：消息窗口、turn 状态/工具时间线、turn 摘要、
 * 流式输出、排队消息预览。端特有区块全部走 slot/props 注入。
 *
 * 滚动模型统一为 webui 版：`followOutput` state + 96px 离底阈值 +
 * 平滑 scrollTo；desktop 原先的 rAF/ref 模型（48px 阈值）收敛到这里。
 */
export function ChatPanel({
  chat,
  input,
  toolbar,
  banner,
  planHandoff,
  emptyState,
  bubbleProps,
  onOpenChangeView,
  queuePreviewPosition = "below-input",
  scrollToBottomFab = false,
}: ChatPanelProps) {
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
    regenerateLastTurn,
    canRegenerate,
  } = chat;

  const chatRef = useRef<HTMLDivElement>(null);
  const historyAnchorRef = useRef<{ height: number; top: number } | null>(null);
  const [followOutput, setFollowOutput] = useState(true);
  const reducedMotion = usePrefersReducedMotion();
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

  const lastContentLen = messages[messages.length - 1]?.content.length ?? 0;
  // 帧间隙内的最新跟随意图：handleScroll 同步写入，帧回调执行前复查，
  // 保证"用户已上翻"能拦住已排队的自动滚动。
  const followOutputRef = useRef(followOutput);
  const scrollFrameRef = useRef<number | null>(null);

  // 流式 Markdown：源文本每次增量都变，节流窗口内的最新值放 ref，
  // 到期只 parse 一次；重置流式态时清掉在途定时器，避免回填旧内容。
  const [streamingHtml, setStreamingHtml] = useState("");
  const streamingSourceRef = useRef("");
  const streamingRenderTimerRef = useRef<number | null>(null);

  // 新用户消息落地后回到最新窗口：用户此前点过"显示更早"时窗口被钉住，
  // 刚发送的气泡会落进 hiddenAfter 而看不见；同时恢复跟随，让下面的
  // 内容长度 effect 把视口带回底部（用户上翻后自己发消息也应看到结果）。
  const lastMessage = messages[messages.length - 1];
  // 重新生成入口只挂在最后一条 assistant 气泡上：失败轮仍走状态栏的
  // retry；流式中/历史未定（turnStatus 为 null 但最后一条是 assistant，
  // 即刚加载的历史）也允许重新生成。
  const showRegenerate =
    canRegenerate === true &&
    !streaming &&
    (turnStatus === null || turnStatus === "completed") &&
    lastMessage?.role === "assistant";

  useEffect(() => {
    if (lastMessage?.role !== "user") return;
    followOutputRef.current = true;
    setFollowOutput(true);
    showLatest();
  }, [lastMessage?.id, lastMessage?.role, showLatest]);

  // 滚动跟随：rAF 合帧，流式期间每帧最多一次 scrollTo（原先每个 length 变化都
  // 立即 smooth scroll，动画连续排队、互相重定向）。仅 followOutput（用户贴近
  // 底部）时跟随；帧回调前复查 ref，用户在帧间隙上翻则丢弃本次滚动。
  // 流式期间用 auto：内容每帧都在长，smooth 动画永远追不上目标，只会让视口
  // 滞后于最新 token；一次性跳转反而稳定。系统要求减动效时同样不播动画。
  useEffect(() => {
    if (!followOutput || !chatRef.current) return;
    scheduleScrollFrame(scrollFrameRef, () => {
      scrollFrameRef.current = null;
      const el = chatRef.current;
      if (el && followOutputRef.current) {
        scrollElementToBottom(el, reducedMotion || streaming ? "auto" : "smooth");
      }
    });
  }, [messages.length, lastContentLen, streamingContent.length, toolAnnotations.length, reasoning.length, followOutput, reducedMotion, streaming]);

  useEffect(() => () => cancelScrollFrame(scrollFrameRef), []);

  useEffect(() => {
    streamingSourceRef.current = streamingContent;
    if (!streamingContent) {
      if (streamingRenderTimerRef.current !== null) {
        window.clearTimeout(streamingRenderTimerRef.current);
        streamingRenderTimerRef.current = null;
      }
      setStreamingHtml("");
      return;
    }
    if (streamingRenderTimerRef.current !== null) return;
    streamingRenderTimerRef.current = window.setTimeout(() => {
      streamingRenderTimerRef.current = null;
      const source = streamingSourceRef.current;
      if (source) setStreamingHtml(renderMarkdown(source));
    }, STREAMING_RENDER_MS);
  }, [streamingContent]);

  useEffect(() => () => {
    if (streamingRenderTimerRef.current !== null) {
      window.clearTimeout(streamingRenderTimerRef.current);
    }
  }, []);

  const handleScroll = () => {
    const el = chatRef.current;
    if (!el) return;
    const follow = el.scrollHeight - el.scrollTop - el.clientHeight < 96;
    followOutputRef.current = follow;
    setFollowOutput(follow);
  };

  const scrollToBottom = () => {
    const el = chatRef.current;
    if (!el) return;
    followOutputRef.current = true;
    setFollowOutput(true);
    scrollElementToBottom(el, reducedMotion ? "auto" : "smooth");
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

  // 工具时间线的开合由本地 state 承载：onToggle 回写用户手动折叠意图；
  // 失败只在出现新失败 id 时自动展开一次，不随每次渲染强制覆盖。
  const lastToolFailureId = toolAnnotations.reduce<string | null>(
    (found, a) => (a.success === false ? a.id : found),
    null,
  );
  const [timelineOpen, setTimelineOpen] = useState(false);
  const autoExpandedFailureRef = useRef<string | null>(null);
  useEffect(() => {
    if (lastToolFailureId && autoExpandedFailureRef.current !== lastToolFailureId) {
      autoExpandedFailureRef.current = lastToolFailureId;
      setTimelineOpen(true);
    }
  }, [lastToolFailureId]);

  /* Queued messages preview. Each pill is the user's submission
     captured while a turn was streaming; they drain FIFO into `send`
     once the current turn ends. The X button removes an individual
     item without dispatching it. */
  const queuePreview = pendingQueue.length > 0 && (
    <div className="queued-messages" aria-label={t("chat.queue.ariaLabel")}>
      <div className="queued-messages-header">
        <span>{t("chat.queued", { count: pendingQueue.length })}</span>
        <span className="queued-messages-hint">{t("chat.queue.afterCurrent")}</span>
      </div>
      <div className="queued-messages-list">
        {pendingQueue.map((item, i) => (
          <div key={item.id} className="queued-message">
            <Icon name="clock" size={13} className="text-content-4 shrink-0" />
            <span className="queued-message-text">
              {item.text.replace(DATA_URL_PATTERN, t("chat.queue.imagePlaceholder"))}
            </span>
            <button
              type="button"
              className="queued-message-remove"
              onClick={() => removeFromQueue(i)}
              aria-label={t("chat.queue.remove", { index: i + 1 })}
              title={t("chat.queue.removeTitle")}
            >
              <Icon name="close" size={13} />
            </button>
          </div>
        ))}
      </div>
    </div>
  );

  return (
    <div className="flex flex-col flex-1 min-h-0 h-full">
      {toolbar}
      {banner}
      {chat.pendingTurn && chat.resumePendingTurn ? (
        <Suspense fallback={null}>
          <PendingTurnBanner
            pendingTurn={chat.pendingTurn}
            onResume={chat.resumePendingTurn}
          />
        </Suspense>
      ) : null}

      <div ref={chatRef} onScroll={handleScroll} className="relative flex-1 overflow-y-auto bg-base" role="log" tabIndex={0}>
        {hiddenBefore > 0 && (
          <button type="button" onClick={handleShowEarlier} className="mx-auto block px-4 py-2 text-xs text-brand hover:underline">
            {t("chat.history.showEarlier", { count: earlierCount })}
          </button>
        )}
        {visibleMessages.map((msg) => (
          <MessageBubble
            key={msg.id}
            message={msg}
            {...bubbleProps?.(msg)}
            onRegenerate={
              showRegenerate && msg.id === lastMessage?.id ? regenerateLastTurn : undefined
            }
          />
        ))}
        {hiddenAfter > 0 && (
          <div className="flex items-center justify-center gap-4 px-4 py-2 text-xs">
            <button type="button" onClick={showLater} className="min-h-8 rounded px-2 text-brand hover:bg-surface-2 hover:underline">
              {t("chat.history.showNewer", { count: newerCount })}
            </button>
            <button type="button" onClick={showLatest} className="min-h-8 rounded px-2 text-content-3 hover:bg-surface-2 hover:text-content-1">
              {t("chat.history.showLatest")}
            </button>
          </div>
        )}

        {planHandoff}

        {(turnStatus !== null || toolAnnotations.length > 0 || turnSummary !== null) && (
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-2 px-4 py-4">
            {/* 当前 turn 的统一状态；终态保留到下一轮开始。 */}
            {turnStatus && (
              <div className="flex items-center gap-2 text-xs text-content-4 px-1" aria-live="polite">
                <span
                  className={`inline-block w-2 h-2 rounded-full ${streaming ? "animate-pulse" : ""}`}
                  style={{
                    background: turnStatus === "failed"
                      ? "var(--color-danger)"
                      : turnStatus === "cancelled"
                        ? "var(--content-4)"
                        : activeTool ? "var(--color-warning)" : "var(--color-success)",
                  }}
                />
                <span className={`inline-flex items-center gap-1.5 ${activeTool ? "text-content-2" : ""}`}>
                  {streaming && activeTool ? (
                    <>
                      {/* 状态点颜色只是辅助，文本+图标是状态的主载体。 */}
                      <Icon name="tools" size={12} className="shrink-0" />
                      <span className="sr-only">{t("chat.streaming.running")}</span>
                      {`${activeTool.name} · ${formatElapsed(Math.max(0, Math.floor((Date.now() - activeTool.startedAt) / 1000)))}`}
                    </>
                  ) : streaming ? (
                    t("chat.thinking", { time: formatElapsed(elapsed) })
                  ) : (
                    t(`chat.turnStatus.${turnStatus}`, { time: formatElapsed(elapsed) })
                  )}
                </span>
                {turnStatus === "failed" && (
                  <button
                    type="button"
                    onClick={retryLastTurn}
                    className="ml-auto inline-flex items-center gap-1 rounded border border-border-1 px-2 py-1 text-content-3 hover:border-brand hover:text-content-1"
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
                    className="ml-auto inline-flex items-center gap-1 rounded border border-border-1 px-2 py-1 text-content-3 hover:border-brand hover:text-content-1"
                  >
                    <Icon name="diff" size={12} />
                    {t("chat.summary.viewChanges")}
                  </button>
                )}
              </div>
            )}
            {toolAnnotations.length > 0 && (
              <details
                className="tool-timeline"
                open={timelineOpen}
                onToggle={(e) => setTimelineOpen(e.currentTarget.open)}
              >
                <summary>
                  <Icon name="tools" size={14} />
                  {t("chat.toolsRun", { count: toolAnnotations.length })}
                </summary>
                <div className="tool-timeline-list">
                {toolAnnotations.map((a) => {
                  // 实时耗时:call 状态显示自 startedAt 至今;result 显示保存的 durationMs。
                  const liveMs = a.type === "call" && a.startedAt
                    ? Date.now() - a.startedAt
                    : a.durationMs;
                  const durStr = liveMs !== undefined
                    ? liveMs < 1000 ? `${liveMs}ms` : `${(liveMs / 1000).toFixed(1)}s`
                    : null;
                  return (
                    <div
                      key={a.id}
                      className={`tool-timeline-item ${a.type === "call" ? "running" : a.success === false ? "failed" : "done"}`}
                    >
                      <Icon name={a.type === "call" ? "loading" : a.success === false ? "error" : "check"} size={13} />
                      <span className="font-mono">{a.label}</span>
                      <span>{t(a.type === "call" ? "chat.streaming.running" : a.success === false ? "chat.streaming.failed" : "chat.streaming.done")}</span>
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
                  {t("chat.summary.title")}
                  <span className="ml-auto font-mono text-xs">
                    {t("chat.summary.overview", {
                      files: turnSummary.files_changed.length,
                      commands: turnSummary.commands.length,
                      tests: turnSummary.commands.filter((command) => command.is_test).length,
                      tokens: turnSummary.prompt_tokens + turnSummary.completion_tokens,
                    })}
                  </span>
                </summary>
                <div className="tool-timeline-list px-2 py-2 space-y-2">
                  {turnSummary.files_changed.length > 0 && onOpenChangeView && (
                    <div className="flex flex-wrap gap-1.5 pr-2">
                      <button
                        type="button"
                        onClick={() => onOpenChangeView("review", turnSummary.files_changed)}
                        className="inline-flex items-center gap-1 rounded border border-border-1 px-2 py-1 text-content-2 hover:border-brand hover:text-content-1"
                      >
                        <Icon name="review" size={12} />
                        {t("chat.summary.reviewChanges")}
                      </button>
                      <button
                        type="button"
                        onClick={() => onOpenChangeView("git", turnSummary.files_changed)}
                        className="inline-flex items-center gap-1 rounded border border-border-1 px-2 py-1 text-content-2 hover:border-brand hover:text-content-1"
                      >
                        <Icon name="git" size={12} />
                        {t("chat.summary.commitHistory")}
                      </button>
                    </div>
                  )}
                  {turnSummary.files_changed.length > 0 && (
                    <div>
                      <div className="mb-1 text-content-4">{t("chat.summary.files")}</div>
                      {turnSummary.files_changed.map((path) => (
                        <div key={path} className="truncate font-mono text-content-2" title={path}>{path}</div>
                      ))}
                    </div>
                  )}
                  {turnSummary.commands.length > 0 && (
                    <div>
                      <div className="mb-1 text-content-4">{t("chat.summary.commands")}</div>
                      {turnSummary.commands.map((command, index) => (
                        <div key={`${index}:${command.command}`} className="grid grid-cols-[14px_minmax(0,1fr)] items-start gap-1.5 py-0.5">
                          <Icon name={command.success ? "check" : "error"} size={12} className={command.success ? "text-success" : "text-danger"} />
                          <span className="truncate font-mono text-content-2" title={command.command}>
                            {command.is_test ? t("chat.summary.testPrefix") : "$"} {command.command}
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
              <div className="border-l-2 border-brand pl-4" aria-live="off">
                <div className="mb-2 text-xs font-semibold text-content-3">{t("chat.agent")}</div>
                {streamingHtml ? (
                  <div
                    className="md-content max-w-none text-content-2"
                    dangerouslySetInnerHTML={{ __html: streamingHtml }}
                  />
                ) : (
                  <div className="md-content max-w-none whitespace-pre-wrap break-words text-content-2">
                    {streamingContent}
                  </div>
                )}
              </div>
            )}
          </div>
        )}

        {messages.length === 0 && !streaming && emptyState}
      </div>
      {scrollToBottomFab && !followOutput && (
        <button type="button" className="scroll-to-bottom" onClick={scrollToBottom}>
          <Icon name="chevronDown" size={15} />
          {t("chat.latest")}
        </button>
      )}

      {queuePreviewPosition === "above-input" && queuePreview}
      {input}
      {queuePreviewPosition === "below-input" && queuePreview}
    </div>
  );
}
