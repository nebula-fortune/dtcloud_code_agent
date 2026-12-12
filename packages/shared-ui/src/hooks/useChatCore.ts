import { useCallback, useEffect, useRef, useState } from "react";
import { isTurnActive, type TurnStatus, type TurnSummary } from "../types/turn";
import { useElapsedTimer } from "./useElapsedTimer";
import { createChatPerformanceTracker } from "../lib/chatPerformance";
import {
  applyToolCall,
  applyToolResult,
  settleRunningAnnotations,
} from "../lib/chatAnnotations";
import type {
  ChatStreamEvent,
  ChatTransport,
  Message,
  PendingTurnInfo,
  ToolAnnotation,
  ToolEventData,
} from "../types/chat";

/**
 * Streaming performance contract
 * ------------------------------
 * Without throttling, a single long stream triggers N `setStreamingContent`
 * calls — each forces the chat panel to re-render and re-run markdown
 * rendering over the *entire* accumulated text. That is O(N²) in the chunk
 * count and pegs the main thread on every provider delta.
 *
 * Fix: coalesce deltas via `requestAnimationFrame`. The hook buffers
 * incoming chunks in a ref and flushes them at most once per frame (≈16ms
 * at 60Hz). Downstream panels render the buffered text as *escaped plain
 * text* during streaming (no markdown parsing) and only apply markdown once
 * the stream is finalized.
 *
 * The same contract covers `reasoning` deltas: they accumulate into a ref
 * and share the text path's animation frame, so a long reasoning stream
 * also costs ≤1 `setReasoning` per frame instead of one per chunk.
 */

/** 端内文案/格式化注入点：两端 i18n key 与错误格式不同，由薄壳提供。 */
export interface ChatCoreText {
  /** 错误事件/异常落库为 assistant 消息时的文案。 */
  formatErrorMessage: (detail: string) => string;
  /** catch 到的异常 → 可读字符串（webui: String(e)；desktop: formatError）。 */
  describeError: (error: unknown) => string;
  /** stop 落库部分输出时追加的取消标记（含前导换行）。 */
  cancelledSuffix: () => string;
  /** turn 因取消/中断结束时，未完结工具的摘要。 */
  cancelled?: () => string;
  /** done 时仍未完结工具的摘要（仅 settleToolsOnDone）。 */
  toolIncomplete?: () => string;
  /** 响应流无终止事件时的提示。 */
  streamInterrupted?: () => string;
  /** 旧负载缺 name 时的兜底标签（desktop）。 */
  toolCallLabel?: () => string;
  toolResultLabel?: () => string;
  /** result 事件摘要来源（分叉：webui 归纳 result 文本；desktop 取 payload.summary）。 */
  toolResultSummary?: (data: ToolEventData) => string | undefined;
  /** settle 未完结工具前对摘要做归一化（webui 单行截断；desktop 原样）。 */
  settleSummary?: (summary: string) => string;
}

/**
 * 两端已确认的行为分叉开关，全部默认贴近 webui 之外的"最小行为"。
 * 每个开关对应一处真实分叉，见各字段注释；新增端前应先确认能否收敛。
 */
export interface ChatCoreBehavior {
  /** done 时把未完结工具标记为失败（webui；desktop 保留 call 状态）。 */
  settleToolsOnDone: boolean;
  /** stop 时丢弃未完结工具而非标记失败（desktop；webui 标记失败）。 */
  dropRunningToolsOnStop: boolean;
  /** 工具注释按 rAF 合帧提交（防 O(n²) 克隆风暴；两端统一开启，false 仅保留给即时模式测试）。 */
  coalesceAnnotations: boolean;
  /** 本地命令（不经过流）结束后也触发队列排空（desktop idleVersion；webui 无）。 */
  drainAfterLocalCommands: boolean;
  /** 卸载时通知后端取消在跑的 turn（webui；desktop 仅注销监听）。 */
  cancelOnUnmount: boolean;
  /** stop 落库时取未合帧的全量文本（desktop；webui 取最近已提交帧）。 */
  captureUnflushedTextOnStop: boolean;
  /** stop 时把缓冲中的 reasoning 同步落库（webui；desktop 直接丢弃）。 */
  flushReasoningOnStop: boolean;
  /**
   * send 是否在 turn 结束时才 resolve（webui：SSE 拉流模型，send await 整个流；
   * desktop：Tauri 推送模型，invoke 返回即 resolve，事件循环在后台任务里跑）。
   */
  awaitTurnCompletion: boolean;
}

/** 暴露给端特有拦截/预处理的写操作。 */
export interface ChatCoreHelpers {
  appendMessage: (role: Message["role"], content: string, idPrefix?: string) => void;
  /** 清空本地会话状态（/clear）；不动后端。 */
  resetConversation: () => void;
}

export interface PrepareMessageContext<TMeta> {
  text: string;
  trimmed: string;
  meta?: TMeta;
  helpers: ChatCoreHelpers;
}

export interface UseChatCoreOptions<TMeta = unknown> {
  transport: ChatTransport<TMeta>;
  /** webui 会话 id；desktop 省略（后端隐式单会话）。 */
  sessionId?: string;
  /** 性能埋点命名空间（两端分开统计）。 */
  perfScope: string;
  text: ChatCoreText;
  behavior: ChatCoreBehavior;
  /** 斜杠命令等本地拦截；返回 true 表示已处理、不进入大模型流程。 */
  interceptCommand?: (trimmed: string, helpers: ChatCoreHelpers) => boolean | Promise<boolean>;
  /**
   * user 消息落库后、发起流之前的端内预处理（desktop: 上下文文件拼接 /
   * 本地问答库拦截 / plan 指纹快照）。返回 null 表示本地已处理完毕、终止派发。
   */
  prepareMessage?: (ctx: PrepareMessageContext<TMeta>) => Promise<string | null>;
  /** turn 正常结束（done）回调，拿到最终文本（desktop plan artifact）。 */
  onTurnDone?: (finalText: string, meta?: TMeta) => void;
  /** turn 失败回调；source 区分流内 error 事件与传输层异常。 */
  onTurnFailed?: (error: string, meta: TMeta | undefined, source: "event" | "exception") => void;
  /** stop 完成本地清理后回调（desktop plan applying → ready）。 */
  onStop?: () => void;
  /** retry 重发前改写存储的 meta（desktop 丢弃一次性 mode/指纹，回到当前 mode）。 */
  retryMeta?: (meta: TMeta | undefined) => TMeta | undefined;
}

interface ActiveTool {
  name: string;
  startedAt: number;
}

/** 排队消息：id 入队时生成，供 ChatPanel 作稳定 key（替代易碰撞的 index+文本前缀）。 */
export interface QueuedMessage {
  id: string;
  text: string;
}

function scheduleFrameCallback(idRef: { current: number | null }, flush: () => void) {
  if (idRef.current !== null) return;
  if (typeof requestAnimationFrame === "function") {
    idRef.current = requestAnimationFrame(flush);
  } else {
    // SSR / 无 rAF 的测试环境：退化为宏任务。
    idRef.current = setTimeout(flush, 16) as unknown as number;
  }
}

function cancelFrameCallback(idRef: { current: number | null }) {
  if (idRef.current === null) return;
  if (typeof cancelAnimationFrame === "function") {
    cancelAnimationFrame(idRef.current);
  } else {
    clearTimeout(idRef.current);
  }
  idRef.current = null;
}

export function useChatCore<TMeta = unknown>(options: UseChatCoreOptions<TMeta>) {
  const { transport, sessionId, behavior } = options;
  // options 薄壳每 render 重建（t 闭包等），用 ref 保证回调始终读最新值，
  // 同时保持核心回调身份稳定，避免 drain 等 effect 被无谓重触发。
  const optionsRef = useRef(options);
  useEffect(() => {
    optionsRef.current = options;
  });

  const [messages, setMessages] = useState<Message[]>([]);
  const [turnStatus, setTurnStatus] = useState<TurnStatus | null>(null);
  const streaming = isTurnActive(turnStatus);
  // `streamingContent` 是最近一帧提交的纯文本快照，每 rAF 最多更新一次。
  // 与 `messages` 分开，避免流结束时把整段流回放进 React diff。
  const [streamingContent, setStreamingContent] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [turnSummary, setTurnSummary] = useState<TurnSummary | null>(null);
  const [reasoning, setReasoning] = useState("");
  const { elapsed, startTimer, stopTimer, formatElapsed } = useElapsedTimer();
  const abortRef = useRef<AbortController | null>(null);
  const sidRef = useRef(sessionId);
  sidRef.current = sessionId;
  const msgId = useRef(0);
  // rAF 合帧：text delta 以 chunk 粒度 O(1) push 进 chunks 缓冲，flush 时一次性
  // join——避免长流 `text += chunk` 的 O(n²) 拼接。committedChunkCount/committedText
  // 是最近一次提交的快照，用于跳过无变化帧的 setState。
  const textChunksRef = useRef<string[]>([]);
  const committedChunkCountRef = useRef(0);
  const committedTextRef = useRef("");
  // reasoning 与 text 同模式：chunk 粒度 O(1) push，flush 时一次性 join，
  // 避免长推理流 `+=` 逐块拼接的 O(n²) 字符拷贝。
  const reasoningChunksRef = useRef<string[]>([]);
  const committedReasoningLenRef = useRef(0);
  const rafIdRef = useRef<number | null>(null);
  // 工具注释：ref 持有权威列表（事件循环内以 provider 速度写入），state 按
  // behavior.coalesceAnnotations 决定每帧快照还是逐事件同步。
  const annotationsRef = useRef<ToolAnnotation[]>([]);
  const annotationsRafRef = useRef<number | null>(null);
  // 活动工具：最后一次 tool_call 的 {name, startedAt}，由匹配 tool_result 清空。
  const activeToolRef = useRef<ActiveTool | null>(null);
  const [activeTool, _setActiveTool] = useState<ActiveTool | null>(null);
  const activeToolRafRef = useRef<number | null>(null);
  const isMountedRef = useRef(true);

  // streaming 期间提交的消息进 FIFO 队列，turn 结束（done/error/stop）后自动派发。
  // pendingQueueRef 同步镜像 state，供 drain effect 在同一 commit 内读到最新队列。
  const [pendingQueue, setPendingQueue] = useState<QueuedMessage[]>([]);
  const pendingQueueRef = useRef<QueuedMessage[]>([]);
  const queuedId = useRef(0);
  const [idleVersion, setIdleVersion] = useState(0);
  // sendRef 让 drain effect 调用最新的 send 绑定，避免 send→setState→effect 回环。
  const sendRef = useRef<(text: string, meta?: TMeta) => Promise<void>>(async () => {});
  const lastRequestRef = useRef<{ text: string; meta?: TMeta } | null>(null);
  // React state 更新是异步的，单独用 ref 防止同一事件循环内重复发起请求。
  const dispatchingRef = useRef(false);
  // 同步的"turn 进行中"标记：从派发落地（prepared 完成）到 finally 清理之间为 true，
  // 让同一 tick 内随后的 send 走排队而不是依赖尚未生效的 streaming state。
  const turnActiveRef = useRef(false);
  const performanceTrackerRef = useRef(createChatPerformanceTracker(options.perfScope));

  useEffect(() => {
    pendingQueueRef.current = pendingQueue;
  }, [pendingQueue]);

  const nextMessageId = useCallback((prefix: string) => `${prefix}-${++msgId.current}`, []);

  const appendMessage = useCallback(
    (role: Message["role"], content: string, idPrefix = "a") => {
      setMessages((prev) => [...prev, { role, content, id: nextMessageId(idPrefix) }]);
    },
    [nextMessageId],
  );

  // ── rAF 合帧 ──

  /**
   * 提交自上次 flush 后新增的 reasoning chunk。
   * 不能用 `chunks.join("")`：那会在每一帧重新拷贝全部已累积文本，
   * 长推理流下仍是 O(n²)。这里只拼接增量并用函数式更新追加。
   */
  const commitReasoningDelta = useCallback(() => {
    const chunks = reasoningChunksRef.current;
    if (chunks.length === committedReasoningLenRef.current) return;
    const delta = chunks.slice(committedReasoningLenRef.current).join("");
    committedReasoningLenRef.current = chunks.length;
    setReasoning((prev) => prev + delta);
  }, []);

  const flushFrame = useCallback(() => {
    rafIdRef.current = null;
    // 竞态修复：卸载（如流式中点击 New Session）后已排队的 rAF 仍可能执行，
    // 此时任何 setState 都必须 no-op。
    if (!isMountedRef.current) return;
    const chunks = textChunksRef.current;
    if (chunks.length !== committedChunkCountRef.current) {
      // 只追加新增 chunk；`join("")` 全量重拼会让每帧拷贝整个回复。
      committedTextRef.current += chunks.slice(committedChunkCountRef.current).join("");
      committedChunkCountRef.current = chunks.length;
      setStreamingContent(committedTextRef.current);
    }
    commitReasoningDelta();
  }, [commitReasoningDelta]);

  const scheduleFrame = useCallback(() => {
    scheduleFrameCallback(rafIdRef, flushFrame);
  }, [flushFrame]);

  /** text delta 合帧：chunk 已入缓冲，同一帧内多个 chunk 合并成一次 setStreamingContent。 */
  const scheduleFlush = useCallback(() => {
    scheduleFrame();
  }, [scheduleFrame]);

  /** 流终结路径（error/stop/中断）同步提交缓冲的 reasoning，避免滞留在 ref。 */
  const flushReasoningSync = useCallback(() => {
    commitReasoningDelta();
  }, [commitReasoningDelta]);

  const resetStreamingBuffers = useCallback(() => {
    textChunksRef.current = [];
    committedChunkCountRef.current = 0;
    committedTextRef.current = "";
    reasoningChunksRef.current = [];
    committedReasoningLenRef.current = 0;
    cancelFrameCallback(rafIdRef);
  }, []);

  // ── 工具注释提交 ──

  const scheduleAnnotationsCommit = useCallback(() => {
    if (annotationsRafRef.current !== null) return;
    scheduleFrameCallback(annotationsRafRef, () => {
      annotationsRafRef.current = null;
      // React state 需要新数组身份才能触发 diff；每帧最多一次克隆。
      setToolAnnotations([...annotationsRef.current]);
    });
  }, []);

  const cancelAnnotationsCommit = useCallback(() => {
    cancelFrameCallback(annotationsRafRef);
  }, []);

  const commitAnnotations = useCallback(() => {
    if (optionsRef.current.behavior.coalesceAnnotations) {
      scheduleAnnotationsCommit();
    } else {
      setToolAnnotations([...annotationsRef.current]);
    }
  }, [scheduleAnnotationsCommit]);

  const scheduleActiveToolCommit = useCallback(() => {
    if (activeToolRafRef.current !== null) return;
    scheduleFrameCallback(activeToolRafRef, () => {
      activeToolRafRef.current = null;
      if (!isMountedRef.current) return;
      _setActiveTool(activeToolRef.current);
    });
  }, []);

  /** turn 终结时把未完结工具标记为失败并同步提交（不经过合帧）。 */
  const settleRunningTools = useCallback((summary: string) => {
    const text = optionsRef.current.text;
    annotationsRef.current = settleRunningAnnotations(
      annotationsRef.current,
      text.settleSummary ? text.settleSummary(summary) : summary,
    );
    activeToolRef.current = null;
    _setActiveTool(null);
    setToolAnnotations([...annotationsRef.current]);
  }, []);

  /** /clear 用的本地重置：不动后端，清空消息、队列与全部流式缓冲。 */
  const resetConversation = useCallback(() => {
    setMessages([]);
    setTurnStatus(null);
    setTurnSummary(null);
    setReasoning("");
    setStreamingContent("");
    setToolAnnotations([]);
    annotationsRef.current = [];
    cancelAnnotationsCommit();
    activeToolRef.current = null;
    _setActiveTool(null);
    setPendingQueue([]);
    pendingQueueRef.current = [];
    resetStreamingBuffers();
  }, [cancelAnnotationsCommit, resetStreamingBuffers]);

  /** 本地命令（不经过流）结束：解除派发守卫，按分叉开关决定是否触发排空。 */
  const finishLocalDispatch = useCallback(() => {
    dispatchingRef.current = false;
    if (optionsRef.current.behavior.drainAfterLocalCommands) {
      setIdleVersion((version) => version + 1);
    }
  }, []);

  // ── 会话切换时的状态缓存 ──
  //
  // 切走再切回来不该「一片空白」：把**已结算**的状态按会话存一份，切回时恢复，
  // 而不是重新拉历史。为什么必须缓存而不是只靠 loadHistory：后台仍在跑的 turn
  // 还没落盘，重新拉历史会把它当前的进度盖掉。
  //
  // 刻意不缓存流式中间态（turnStatus / 正在生成的文本）：那是「这一轮正在跑」的
  // 瞬时状态，跨会话恢复它会让界面假装还在流式输出。切回后要追平进度由 pendingTurn
  // 提示与下一次 loadHistory 负责。
  interface SessionSnapshot {
    messages: Message[];
    toolAnnotations: ToolAnnotation[];
    turnSummary: TurnSummary | null;
    pendingQueue: QueuedMessage[];
    /**
     * 切走时的**事件水位**（该会话已消费到的 seq）；`null` = 还没取到。
     *
     * 没有它就无从知道「哪些是切走后新产生的」——用 0 当起点会把整轮重放一遍，
     * 消息全重复。所以切走时异步读一次 head 记在这里。
     */
    headSeq: number | null;
  }
  /** 回放入口：`dispatchStream` 定义在后面，effect 里通过 ref 调用。 */
  const replayRef = useRef<
    | ((
        meta: unknown,
        openStream: (signal: AbortSignal) => AsyncIterable<ChatStreamEvent>,
        replay: boolean,
      ) => Promise<void>)
    | null
  >(null);
  const sessionCache = useRef(new Map<string, SessionSnapshot>());
  const prevSessionRef = useRef<string | undefined>(sessionId);
  // 状态快照用 ref 镜像：effect 只依赖 sessionId，不能因为 messages 变化而重跑。
  const latestRef = useRef<SessionSnapshot>({
    messages,
    toolAnnotations,
    turnSummary,
    pendingQueue,
    headSeq: null,
  });
  latestRef.current = { messages, toolAnnotations, turnSummary, pendingQueue, headSeq: null };

  useEffect(() => {
    const previous = prevSessionRef.current;
    if (previous && previous !== sessionId) {
      sessionCache.current.set(previous, latestRef.current);
      // 异步记下切走时的水位（不阻塞切换）。`loadEventsSince(sid, 极大值)` 不返回
      // 事件、只回 head，成本很低。
      const load = transport.loadEventsSince;
      if (load) {
        void load(previous, Number.MAX_SAFE_INTEGER)
          .then(({ headSeq }) => {
            const entry = sessionCache.current.get(previous);
            if (entry) entry.headSeq = headSeq;
          })
          .catch(() => {
            // 取不到水位就保持 null：切回时不回放，退化为「切走那一刻的内容」。
          });
      }
    }
    prevSessionRef.current = sessionId;

    const cached = sessionId ? sessionCache.current.get(sessionId) : undefined;
    if (!cached) return;
    msgId.current = cached.messages.length;
    setMessages(cached.messages);
    setToolAnnotations(cached.toolAnnotations);
    setTurnSummary(cached.turnSummary);
    setPendingQueue(cached.pendingQueue);

    // 追平缺口：只在缺口**以终止事件收尾**时回放。
    // 否则那一轮还在跑，回放会走到「未收到 done 即中断」分支，追加一条错误消息
    // 并把状态标成 failed —— 比不追平糟得多。
    const load = transport.loadEventsSince;
    const runReplay = replayRef.current;
    if (load && runReplay && cached.headSeq !== null && sessionId) {
      const from = cached.headSeq;
      const target = sessionId;
      void load(target, from)
        .then(async ({ headSeq, events }) => {
          cached.headSeq = headSeq;
          // 拉取期间用户可能又切走了：别把旧会话的回放画到新会话上。
          if (prevSessionRef.current !== target) return;
          const last = events[events.length - 1];
          if (events.length === 0 || !last) return;
          if (last.type !== "done" && last.type !== "error") return;
          await runReplay(undefined, async function* replayStream() {
            yield* events;
          }, true);
        })
        .catch(() => {
          // 回放失败不影响已恢复的快照：最坏是这一轮没追平。
        });
    }
  }, [sessionId, transport]);

  // ── 历史加载（仅实现 loadHistory 的传输层） ──

  const loadHistory = useCallback(async () => {
    if (!sessionId || !transport.loadHistory) return;
    // 同一次进程内切回来：以缓存为准（见上方说明），不要用历史盖掉未落盘的进度。
    if (sessionCache.current.has(sessionId)) return;
    const history = await transport.loadHistory(sessionId);
    if (history.length > 0) {
      msgId.current = history.length;
      setMessages(history);
    }
  }, [sessionId, transport]);

  useEffect(() => {
    void loadHistory();
    return () => stopTimer();
  }, [loadHistory, stopTimer]);
  // ── 未完成 turn 恢复提示（仅实现 loadPendingTurn 的传输层） ──

  const [pendingTurn, setPendingTurn] = useState<PendingTurnInfo | null>(null);

  useEffect(() => {
    let cancelled = false;
    const check = async () => {
      if (!transport.loadPendingTurn) return;
      try {
        const pending = await transport.loadPendingTurn(sessionId);
        if (!cancelled) setPendingTurn(pending);
      } catch {
        // 查询失败不打扰主流程：提示条缺位是可接受的降级。
      }
    };
    setPendingTurn(null);
    void check();
    return () => {
      cancelled = true;
    };
  }, [sessionId, transport]);

  /** 注入恢复提示（REPL /resume 等价物）并刷新历史以显示该消息。 */
  const resumePendingTurn = useCallback(async () => {
    if (!transport.resumeTurn || !pendingTurn) return;
    try {
      const resumed = await transport.resumeTurn(sessionId);
      if (resumed) {
        setPendingTurn(null);
        await loadHistory();
      }
    } catch {
      // 注入失败保留提示条，用户可重试。
    }
  }, [loadHistory, pendingTurn, sessionId, transport]);

  // 卸载清理：中断本地流、取消未执行的合帧；按分叉开关通知后端取消 turn。
  // isMountedRef 是竞态修复：已排队的 rAF 回调在卸载后仍可能触发。
  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
      stopTimer();
      cancelFrameCallback(rafIdRef);
      cancelAnnotationsCommit();
      abortRef.current?.abort();
      if (optionsRef.current.behavior.cancelOnUnmount && sidRef.current) {
        transport.cancel(sidRef.current).catch(() => {});
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // ── 派发 ──

  /**
   * 公共流式派发：send 与 regenerate 共用 turn 状态初始化、事件归约、
   * 终止/异常归并与缓冲清理；差异只在 openStream 提供的事件源。
   */
  const dispatchStream = useCallback(
    async (
      meta: TMeta | undefined,
      openStream: (signal: AbortSignal) => AsyncIterable<ChatStreamEvent>,
      // 回放模式：不发 onTurnDone/onTurnFailed（避免触发桌面端的计划产物、工作区
      // 指纹等副作用），也不清空既有工具注解（那会把切走前的注解抹掉）。
      replay = false,
    ) => {
      const { text: textOptions } = optionsRef.current;

      setTurnStatus("running");
      turnActiveRef.current = true;
      setStreamingContent("");
      if (!replay) {
        // 回放不要把切走前已经渲染出来的工具注解与摘要清掉。
        setToolAnnotations([]);
        setTurnSummary(null);
        annotationsRef.current = [];
      }
      cancelAnnotationsCommit();
      setReasoning("");
      resetStreamingBuffers();
      startTimer();
      performanceTrackerRef.current.start();

      const assistantId = nextMessageId("a");
      const abortController = new AbortController();
      abortRef.current = abortController;

      const reduceOptions = {
        toolCallLabel: () => textOptions.toolCallLabel?.() ?? "tool",
        toolResultLabel: () => textOptions.toolResultLabel?.() ?? "tool",
        toolResultSummary: textOptions.toolResultSummary,
      };

      /**
       * 单条流事件 → 状态变更。**实时流与回放共用这一个 reducer**。
       *
       * 之所以必须共用：回放（切回仍在后台跑的会话）如果另写一套渲染逻辑，两边的
       * 消息拼接、工具注解 settle、终止收尾会慢慢漂移，最后表现为「实时看得到、
       * 回放看不到」这种最难查的差异。
       *
       * 返回 `terminal` 表示该事件是终止事件（done / error），收尾由调用方负责
       * ——这样实时路径能保留它自己的「未收到终止事件即中断」判断。
       */
      const applyEvent = (event: ChatStreamEvent): { terminal: boolean } => {
        switch (event.type) {
          case "text":
            performanceTrackerRef.current.recordFirstToken();
            textChunksRef.current.push(event.data);
            scheduleFlush();
            break;
          case "reasoning":
            reasoningChunksRef.current.push(event.data);
            scheduleFrame();
            break;
          case "tool_call": {
            const now = Date.now();
            annotationsRef.current = applyToolCall(annotationsRef.current, event.data, reduceOptions, now);
            // 活动工具 = 最后一个未结束的 call（若有）。
            if (event.data.name !== undefined) {
              activeToolRef.current = { name: event.data.name, startedAt: now };
              scheduleActiveToolCommit();
            }
            commitAnnotations();
            break;
          }
          case "tool_result": {
            const { annotations, completed } = applyToolResult(
              annotationsRef.current,
              event.data,
              reduceOptions,
              Date.now(),
            );
            annotationsRef.current = annotations;
            if (completed.durationMs !== undefined) {
              performanceTrackerRef.current.recordToolDuration(completed.durationMs, {
                tool: completed.label,
                success: completed.success ?? false,
              });
            }
            // 工具结束：如果当前活动工具就是它，清空活动标记。
            if (event.data.name !== undefined && activeToolRef.current?.name === event.data.name) {
              activeToolRef.current = null;
              scheduleActiveToolCommit();
            }
            commitAnnotations();
            break;
          }
          case "turn_summary":
            setTurnSummary(event.data);
            break;
          case "done": {
            // done 前 <1 帧到达的工具 tick 先强制提交，再按分叉开关 settle，
            // 避免面板"丢掉"最后一条工具记录。
            cancelAnnotationsCommit();
            if (behavior.settleToolsOnDone) {
              settleRunningTools(textOptions.toolIncomplete?.() ?? "");
            } else {
              // settle 分支内部会同步提交；不 settle 的端也必须同步提交
              // 权威快照——合帧模式下 done 会取消挂起帧，若不同步补交，
              // 紧邻 done 的 tool_result 会永久丢失（即时模式下幂等）。
              setToolAnnotations([...annotationsRef.current]);
            }
            // 最终文本一次性 join；流式期间的增量提交不影响这里的结果。
            const assistantText = textChunksRef.current.join("");
            if (!replay) optionsRef.current.onTurnDone?.(assistantText, meta);
            if (assistantText.trim()) {
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: assistantText, id: assistantId },
              ]);
            }
            resetStreamingBuffers();
            setStreamingContent("");
            setReasoning("");
            setTurnStatus("completed");
            abortRef.current = null;
            stopTimer();
            return { terminal: true };
          }
          case "error":
            cancelAnnotationsCommit();
            // 提交仍滞留在合帧缓冲中的 reasoning——本该 flush 的那帧可能不再触发。
            flushReasoningSync();
            settleRunningTools(event.data);
            appendMessage("assistant", textOptions.formatErrorMessage(event.data), "e");
            if (!replay) optionsRef.current.onTurnFailed?.(event.data, meta, "event");
            setTurnStatus("failed");
            abortRef.current = null;
            stopTimer();
            return { terminal: true };
          // 协议已知、UI 暂不消费的事件：显式 no-op（区别于 default 的
          // 未接线告警）。failover/routed/phase 的展示属后续功能。
          case "failover":
          case "routed":
          case "phase":
            break;
          default: {
            // 穷举守卫：协议成员全部显式处理后 event 为 never；新增
            // StreamEvent 变体未在此接线时此行编译报错（三端同步的
            // 编译强制点）。运行时兜底防御传输层异常负载。
            const unhandled: never = event;
            console.warn("[chat-core] unhandled stream event:", unhandled);
            break;
          }
        }
        return { terminal: false };
      };

      const runTurn = async () => {
        let reachedTerminalEvent = false;

        try {
          for await (const event of openStream(abortController.signal)) {
            if (applyEvent(event).terminal) reachedTerminalEvent = true;
          }
          // 流在没有终止事件的情况下关闭（中断）；本地 abort 走 catch/finally，不在此列。
          if (!reachedTerminalEvent && !abortController.signal.aborted) {
            const interrupted = textOptions.streamInterrupted?.() ?? "";
            flushReasoningSync();
            settleRunningTools(interrupted);
            appendMessage("assistant", textOptions.formatErrorMessage(interrupted), "e");
            optionsRef.current.onTurnFailed?.(interrupted, meta, "event");
            setTurnStatus("failed");
          }
        } catch (error) {
          // 本地 stop() 主动中断：状态已由 stop 落好，这里静默退出（finally 仍会清理）。
          if ((error as Error).name !== "AbortError") {
            cancelAnnotationsCommit();
            flushReasoningSync();
            const detail = textOptions.describeError(error);
            settleRunningTools(detail);
            appendMessage("assistant", textOptions.formatErrorMessage(detail), "e");
            optionsRef.current.onTurnFailed?.(detail, meta, "exception");
            setTurnStatus("failed");
            abortRef.current = null;
            stopTimer();
          }
        } finally {
          dispatchingRef.current = false;
          turnActiveRef.current = false;
          if (optionsRef.current.behavior.drainAfterLocalCommands) {
            setIdleVersion((version) => version + 1);
          }
          resetStreamingBuffers();
          setStreamingContent("");
          cancelAnnotationsCommit();
          abortRef.current = null;
          stopTimer();
        }
      };

      // webui（拉流）在 turn 结束时 resolve；desktop（推送）invoke 落地后即 resolve，
      // 事件循环在后台任务里继续。
      if (behavior.awaitTurnCompletion) {
        await runTurn();
      } else {
        void runTurn();
      }
    },
    [
      nextMessageId,
      appendMessage,
      cancelAnnotationsCommit,
      commitAnnotations,
      scheduleActiveToolCommit,
      scheduleFlush,
      scheduleFrame,
      flushReasoningSync,
      resetStreamingBuffers,
      settleRunningTools,
      startTimer,
      stopTimer,
      behavior.settleToolsOnDone,
      behavior.awaitTurnCompletion,
    ],
  );

  // 回放入口：会话切换 effect 在上面，dispatchStream 在下面，用 ref 打通。
  // 回放与实时走同一个 dispatchStream，只是事件源换成缓冲里的缺口。
  replayRef.current = dispatchStream as unknown as typeof replayRef.current;

  const send = useCallback(
    async (text: string, meta?: TMeta) => {
      const trimmed = text.trim();
      if (!trimmed) return;
      // webui 守卫：显式传了 sessionId 但为空时不派发。
      if (options.sessionId !== undefined && !sessionId) return;
      // 流式期间（含本 tick 内刚派发、streaming state 尚未生效）提交的消息进入队列，
      // 当前 turn 结束后自动派发。
      if (streaming || turnActiveRef.current) {
        setPendingQueue((prev) => {
          const next = [...prev, { id: `q-${++queuedId.current}`, text: trimmed }];
          pendingQueueRef.current = next;
          return next;
        });
        return;
      }
      if (dispatchingRef.current) return;
      dispatchingRef.current = true;

      const helpers: ChatCoreHelpers = { appendMessage, resetConversation };

      // 斜杠命令等本地拦截（/clear、/help、desktop 的模块命令等）。
      if (await optionsRef.current.interceptCommand?.(trimmed, helpers)) {
        finishLocalDispatch();
        return;
      }

      appendMessage("user", text, "u");

      // 端内预处理（desktop：上下文文件、问答库、plan 指纹）。
      let outbound = text;
      if (optionsRef.current.prepareMessage) {
        const prepared = await optionsRef.current.prepareMessage({ text, trimmed, meta, helpers });
        if (prepared === null) {
          finishLocalDispatch();
          return;
        }
        outbound = prepared;
      }

      lastRequestRef.current = { text, meta };

      await dispatchStream(meta, (signal) =>
        transport.send(outbound, { sessionId, meta, signal }),
      );
    },
    [
      streaming,
      sessionId,
      transport,
      appendMessage,
      resetConversation,
      finishLocalDispatch,
      dispatchStream,
      options.sessionId,
    ],
  );

  /**
   * 重新生成最后一个 turn：先把本地消息裁剪到最后一个 user 消息（含）——
   * 后端就地回滚并重跑同一输入，不新增 user 行/气泡；随后事件流与 send
   * 完全同构（完成时追加新的 assistant 气泡）。流式、排队或端不支持时忽略。
   */
  const regenerateLastTurn = useCallback(async () => {
    const regenerate = transport.regenerate;
    // 边界 = 最后一条 user 气泡；没有它、端不支持、或正在流式/排队时不派发。
    const lastUser = messages.reduce((index, msg, i) => (msg.role === "user" ? i : index), -1);
    if (
      !regenerate ||
      lastUser < 0 ||
      streaming ||
      turnActiveRef.current ||
      dispatchingRef.current ||
      pendingQueueRef.current.length > 0 ||
      (options.sessionId !== undefined && !sessionId)
    ) {
      return;
    }
    dispatchingRef.current = true;
    // 后端会就地回滚到同一 user 行并重跑；本地同步裁掉尾部，避免闪现旧回复。
    setMessages((prev) => prev.slice(0, lastUser + 1));
    const request = lastRequestRef.current;
    const meta =
      request && optionsRef.current.retryMeta
        ? optionsRef.current.retryMeta(request.meta)
        : request?.meta;
    await dispatchStream(meta, (signal) => regenerate({ sessionId, meta, signal }));
  }, [dispatchStream, messages, sessionId, streaming, transport]);

  // 把最新 send 绑定镜像进 sendRef，drain 经由 ref 调用避免把 send 列为依赖。
  useEffect(() => {
    sendRef.current = send;
  }, [send]);

  // turn 结束时排空队列中下一条。声明在 sendRef 镜像之后，保证同一 commit 内
  // 镜像先执行，否则 drain 会调到闭包里 streaming 仍为 true 的旧 send。
  useEffect(() => {
    if (streaming) return;
    if (dispatchingRef.current) return;
    const queue = pendingQueueRef.current;
    if (queue.length === 0) return;
    const next = queue[0];
    if (next === undefined) return;
    const rest = queue.slice(1);
    pendingQueueRef.current = rest;
    setPendingQueue(rest);
    void sendRef.current(next.text);
  }, [streaming, idleVersion]);

  const stop = useCallback(async () => {
    const textOptions = optionsRef.current.text;
    try {
      await transport.cancel(sidRef.current);
    } catch {
      // 取消失败不阻断本地清理。
    }
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    stopTimer();
    setTurnStatus("cancelled");
    // 取最近一次已提交帧（webui）或未合帧的全量缓冲（desktop），由分叉开关决定。
    const finalText = optionsRef.current.behavior.captureUnflushedTextOnStop
      ? textChunksRef.current.join("")
      : committedTextRef.current;
    if (finalText.trim()) {
      appendMessage("assistant", finalText + textOptions.cancelledSuffix(), "a");
    }
    if (optionsRef.current.behavior.flushReasoningOnStop) {
      // 缓冲区重置前提交已缓冲的 reasoning，与合帧前每 chunk 已落库的行为对齐。
      flushReasoningSync();
    } else {
      setReasoning("");
    }
    resetStreamingBuffers();
    setStreamingContent("");
    cancelAnnotationsCommit();
    if (optionsRef.current.behavior.dropRunningToolsOnStop) {
      annotationsRef.current = annotationsRef.current.filter(
        (annotation) => annotation.type === "result",
      );
      activeToolRef.current = null;
      _setActiveTool(null);
      setToolAnnotations([...annotationsRef.current]);
    } else {
      settleRunningTools(textOptions.cancelled?.() ?? "");
    }
    optionsRef.current.onStop?.();
  }, [
    transport,
    appendMessage,
    cancelAnnotationsCommit,
    flushReasoningSync,
    resetStreamingBuffers,
    settleRunningTools,
    stopTimer,
  ]);

  // 从队列移除一条尚未派发的消息。
  const removeFromQueue = useCallback((index: number) => {
    setPendingQueue((prev) => {
      const next = prev.filter((_, itemIndex) => itemIndex !== index);
      pendingQueueRef.current = next;
      return next;
    });
  }, []);

  const retryLastTurn = useCallback(() => {
    const request = lastRequestRef.current;
    if (turnStatus !== "failed" || !request || dispatchingRef.current) return;
    // 支持重生成的端改走就地回滚：重发同一输入会追加重复 user 行。
    if (transport.regenerate) {
      void regenerateLastTurn();
      return;
    }
    const meta = optionsRef.current.retryMeta
      ? optionsRef.current.retryMeta(request.meta)
      : request.meta;
    void sendRef.current(request.text, meta);
  }, [transport, turnStatus, regenerateLastTurn]);

  return {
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
    canRegenerate: transport.regenerate !== undefined,
    pendingTurn,
    resumePendingTurn,
    send,
    stop,
  };
}
