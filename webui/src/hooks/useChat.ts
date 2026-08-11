import { useState, useRef, useCallback, useEffect } from "react";
import { isTurnActive, type TurnStatus } from "@dtcloud/shared-ui/types/turn";
import { useElapsedTimer } from "@dtcloud/shared-ui/hooks/useElapsedTimer";
import { recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";
import { formatSlashCommandHelp } from "@dtcloud/shared-ui/lib/slashCommands";
import { fetchHistory, streamChat, cancelChat, clearChat } from "../lib/api";
import i18n from "../i18n";
import type { Message, ToolAnnotation, TurnSummary } from "../types";

/**
 * Streaming performance contract
 * ------------------------------
 * Without throttling, a single long stream triggers N `setCurrentAssistant`
 * calls — each forces `ChatPanel` to re-render and re-run `renderMarkdown`
 * over the *entire* accumulated text. That is O(N²) in the chunk count and
 * pegs the main thread on every provider delta.
 *
 * Fix: coalesce deltas via `requestAnimationFrame`. The hook buffers
 * incoming chunks in a ref and flushes them at most once per frame (≈16ms
 * at 60Hz). Downstream `ChatPanel` then renders the buffered text as
 * *escaped plain text* during streaming (no markdown parsing) and only
 * applies `renderMarkdown` once the stream is finalized.
 *
 * The same contract covers `reasoning` deltas: they accumulate into a ref
 * and share the text path's animation frame, so a long reasoning stream
 * also costs ≤1 `setReasoning` per frame instead of one per SSE chunk.
 *
 * Net: stream updates are bounded by the display refresh rate, and the
 * streaming bubble re-renders are O(N) instead of O(N²).
 */

export function useChat(sessionId: string) {
  const [messages, setMessages] = useState<Message[]>([]);
  const [turnStatus, setTurnStatus] = useState<TurnStatus | null>(null);
  const streaming = isTurnActive(turnStatus);
  // `streamingContent` is the latest flushed plain-text snapshot, bounded
  // to ≤1 update per rAF tick. Kept as a separate state from `messages` so
  // committing a final message at stream-end doesn't replay the entire
  // stream through React's diffing.
  const [streamingContent, setStreamingContent] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [turnSummary, setTurnSummary] = useState<TurnSummary | null>(null);
  const [reasoning, setReasoning] = useState("");
  const { elapsed, startTimer, stopTimer, formatElapsed } = useElapsedTimer();
  const abortRef = useRef<AbortController | null>(null);
  const sidRef = useRef(sessionId);
  sidRef.current = sessionId;
  const msgId = useRef(0);
  // rAF coalescing: pending chunks accumulated since the last frame.
  const pendingTextRef = useRef("");
  // The committed (latest flushed) streaming text — used to dedupe
  // setState calls when no new chunk arrived in a given frame.
  const committedTextRef = useRef("");
  // Reasoning deltas share the same coalescing frame as text: accumulated
  // into `pendingReasoningRef` at provider speed, committed to `reasoning`
  // state at most once per rAF tick.
  const pendingReasoningRef = useRef("");
  const committedReasoningRef = useRef("");
  const rafIdRef = useRef<number | null>(null);
  // Tool annotations: mutable ref holds the canonical list (pushed-to during
  // the SSE loop), state mirrors a snapshot of it at most once per rAF tick.
  // Previous shape (push + `[...annotations]` + setState per event) produced
  // an O(n²) clone + re-render storm when a single turn issued a dozen tool
  // calls back-to-back — each push cloned the whole array and forced every
  // consumer of `toolAnnotations` to diff. Now the SSE loop pushes into the
  // ref at provider speed and one setState commit per animation frame
  // surfaces the new snapshot to the panel.
  const annotationsRef = useRef<ToolAnnotation[]>([]);
  const annotationsRafRef = useRef<number | null>(null);
  // 活动工具:最后一次 tool_call 的 {name, startedAt},由 tool_result 清空。
  // 同样用 ref + rAF 提交,避免每个事件都触发 React 重渲染。
  // 用 object 而不是数组,因为一次只跟踪一个活动工具。
  type ActiveTool = { name: string; startedAt: number };
  const activeToolRef = useRef<ActiveTool | null>(null);
  const [activeTool, _setActiveTool] = useState<ActiveTool | null>(null);
  const activeToolRafRef = useRef<number | null>(null);
  const scheduleActiveToolCommit = useCallback(() => {
    if (activeToolRafRef.current !== null) return;
    const flush = () => {
      activeToolRafRef.current = null;
      if (!isMountedRef.current) return;
      _setActiveTool(activeToolRef.current);
    };
    if (typeof requestAnimationFrame === "function") {
      activeToolRafRef.current = requestAnimationFrame(flush);
    } else {
      activeToolRafRef.current = setTimeout(flush, 16) as unknown as number;
    }
  }, []);

  // Messages the user submitted while a turn is streaming. They are
  // dispatched FIFO once the current turn ends (done / error / stop) so the
  // user can keep typing instead of being blocked until the model finishes.
  //
  // `pendingQueueRef` mirrors `pendingQueue` state for the drain effect
  // below, which fires on the streaming false-transition and reads the queue
  // synchronously without going through a setState callback (which would be
  // awkward to combine with kicking off the next `send`).
  const [pendingQueue, setPendingQueue] = useState<string[]>([]);
  const pendingQueueRef = useRef<string[]>([]);
  useEffect(() => {
    pendingQueueRef.current = pendingQueue;
  }, [pendingQueue]);
  // `sendRef` lets the drain effect call the latest `send` binding. Doing
  // this through a ref avoids a `send → setState → new send → effect`
  // round-trip that would lag behind the streaming state change.
  // The ref is declared here (no TDZ risk because `useRef` only allocates
  // the slot) and the binding-update effect sits next to `send` further
  // down — that's the only point where `send` is in scope.
  const sendRef = useRef<(text: string) => Promise<void>>(async () => {});
  const lastRequestRef = useRef<string | null>(null);
  const dispatchingRef = useRef(false);
  const requestStartedAtRef = useRef(0);
  const firstTokenRecordedRef = useRef(false);

  // 工具输出可能很长；时间线只需要足够定位问题的单行摘要。
  const summarizeToolFailure = useCallback((result: string) => {
    const normalized = result.replace(/\s+/g, " ").trim();
    if (!normalized) return i18n.t("runtime.toolFailed");
    return normalized.length > 240 ? `${normalized.slice(0, 239)}…` : normalized;
  }, []);

  const settleRunningTools = useCallback((summary: string) => {
    const completedAt = Date.now();
    annotationsRef.current = annotationsRef.current.map((annotation) => (
      annotation.type === "result" ? annotation : {
        ...annotation,
        type: "result",
        success: false,
        durationMs: annotation.startedAt === undefined
          ? undefined
          : Math.max(0, completedAt - annotation.startedAt),
        summary: summarizeToolFailure(summary),
      }
    ));
    activeToolRef.current = null;
    _setActiveTool(null);
    setToolAnnotations([...annotationsRef.current]);
  }, [summarizeToolFailure]);

  const loadHistory = useCallback(async () => {
    if (!sessionId) return;
    const history = await fetchHistory(sessionId);
    if (history.length > 0) {
      msgId.current = history.length;
      setMessages(history);
    }
  }, [sessionId]);

  useEffect(() => {
    loadHistory();
    return () => stopTimer();
  }, [loadHistory, stopTimer]);

  // On unmount (e.g. New Session remount): abort the local stream and cancel
  // the old session's server-side turn so it doesn't keep running.
  //
  // `isMountedRef` is the **race-fix** half of this cleanup: an rAF callback
  // already in flight at unmount time can still fire AFTER React has torn
  // down the component, calling setState on a detached instance (modern
  // React swallows it but the queued work still runs to completion and
  // holds a strong ref to the closed-over state). The flag is checked at
  // every commit point so a race-window setState simply no-ops.
  const isMountedRef = useRef(true);
  useEffect(() => {
    return () => {
      isMountedRef.current = false;
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = null;
      }
      cancelAnnotationsCommit();
      abortRef.current?.abort();
      if (sidRef.current) {
        cancelChat(sidRef.current).catch(() => {});
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /**
   * Single shared frame flush for text + reasoning. Both accumulate into
   * refs at provider speed; this commits each to state at most once per
   * animation frame, skipping the setState when nothing changed.
   */
  const flushFrame = useCallback(() => {
    rafIdRef.current = null;
    // Race fix: if the component unmounted between scheduling and firing
    // (e.g. user clicked New Session mid-stream), the cleanup cancelled
    // our rAF but the browser may have already begun executing the
    // callback. Bail before any setState.
    if (!isMountedRef.current) return;
    const pending = pendingTextRef.current;
    // Skip setState if nothing actually changed since the last frame —
    // `setStreamingContent` would still bail out via React's Object.is,
    // but we save the function-call overhead.
    if (pending !== committedTextRef.current) {
      committedTextRef.current = pending;
      setStreamingContent(pending);
    }
    const pendingReasoning = pendingReasoningRef.current;
    if (pendingReasoning !== committedReasoningRef.current) {
      committedReasoningRef.current = pendingReasoning;
      setReasoning(pendingReasoning);
    }
  }, []);

  const scheduleFrame = useCallback(() => {
    if (rafIdRef.current !== null) return;
    if (typeof requestAnimationFrame === "function") {
      rafIdRef.current = requestAnimationFrame(flushFrame);
    } else {
      // SSR / test environments without rAF — fall back to microtask.
      rafIdRef.current = setTimeout(flushFrame, 16) as unknown as number;
    }
  }, [flushFrame]);

  /**
   * Coalesce a string delta into the next animation frame. Multiple calls
   * within the same frame collapse into a single `setStreamingContent`.
   * Returns nothing — the caller is the SSE loop, which already pushes
   * chunks at provider speed and shouldn't await the flush.
   */
  const scheduleFlush = useCallback((next: string) => {
    pendingTextRef.current = next;
    scheduleFrame();
  }, [scheduleFrame]);

  /**
   * Coalesce a reasoning delta into the same animation frame as text.
   * Multiple calls within the same frame collapse into a single
   * `setReasoning` commit.
   */
  const scheduleReasoningFlush = useCallback((next: string) => {
    pendingReasoningRef.current = next;
    scheduleFrame();
  }, [scheduleFrame]);

  /**
   * Synchronously commit any buffered reasoning to state. Used on stream
   * end paths (error / abort / stop) where no further frame is guaranteed
   * but the reasoning accumulated so far must not be stranded in the ref.
   */
  const flushReasoningSync = useCallback(() => {
    const pending = pendingReasoningRef.current;
    if (pending !== committedReasoningRef.current) {
      committedReasoningRef.current = pending;
      setReasoning(pending);
    }
  }, []);

  /**
   * Schedule a tool-annotations commit to the next animation frame. Pushes
   * already landed in `annotationsRef`; this just decides whether the
   * committed `toolAnnotations` state should advance. Single setState per
   * frame regardless of how many tool_call/tool_result events arrived in
   * the interval.
   */
  const scheduleAnnotationsCommit = useCallback(() => {
    if (annotationsRafRef.current !== null) return;
    const flush = () => {
      annotationsRafRef.current = null;
      // Only fire setState if the live array diverges from what the panel
      // last saw. Each commit still allocates a fresh array (React state
      // identity must change for the diff to notice), but we do it at
      // most once per frame instead of once per event.
      const pending = annotationsRef.current;
      setToolAnnotations([...pending]);
    };
    if (typeof requestAnimationFrame === "function") {
      annotationsRafRef.current = requestAnimationFrame(flush);
    } else {
      annotationsRafRef.current = setTimeout(flush, 16) as unknown as number;
    }
  }, []);

  const cancelAnnotationsCommit = useCallback(() => {
    if (annotationsRafRef.current !== null) {
      if (typeof cancelAnimationFrame === "function") {
        cancelAnimationFrame(annotationsRafRef.current);
      } else {
        clearTimeout(annotationsRafRef.current);
      }
      annotationsRafRef.current = null;
    }
  }, []);

  const resetStreamingBuffers = useCallback(() => {
    pendingTextRef.current = "";
    committedTextRef.current = "";
    pendingReasoningRef.current = "";
    committedReasoningRef.current = "";
    if (rafIdRef.current !== null) {
      if (typeof cancelAnimationFrame === "function") {
        cancelAnimationFrame(rafIdRef.current);
      } else {
        clearTimeout(rafIdRef.current);
      }
      rafIdRef.current = null;
    }
  }, []);

  const send = useCallback(
    async (text: string) => {
      const trimmed = text.trim();
      if (!trimmed || !sessionId) return;
      // While a turn is already streaming, the submission joins the queue
      // and is dispatched automatically when the current turn ends. The
      // user gets immediate feedback (textarea clears, queue pill appears)
      // without waiting for the SSE loop to drain.
      if (streaming) {
        setPendingQueue((prev) => [...prev, trimmed]);
        return;
      }
      if (dispatchingRef.current) return;
      dispatchingRef.current = true;

      if (trimmed === "/clear") {
        try {
          await clearChat(sessionId);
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
        } catch (error) {
          setMessages((previous) => [...previous, {
            role: "assistant",
            content: i18n.t("runtime.error", { detail: String(error) }),
            id: `e-${++msgId.current}`,
          }]);
        } finally {
          dispatchingRef.current = false;
        }
        return;
      }
      if (trimmed === "/help" || trimmed === "/h") {
        setMessages((previous) => [...previous, {
          role: "assistant",
          content: `**${i18n.t("runtime.commands")}**\n\n${formatSlashCommandHelp("web", i18n.language === "en-US" ? "en-US" : "zh-CN")}`,
          id: `sys-${++msgId.current}`,
        }]);
        dispatchingRef.current = false;
        return;
      }
      lastRequestRef.current = text;

      const userMsg: Message = {
        role: "user",
        content: text,
        id: `u-${++msgId.current}`,
      };
      setMessages((prev) => [...prev, userMsg]);
      setTurnStatus("running");
      setStreamingContent("");
      setToolAnnotations([]);
      setTurnSummary(null);
      annotationsRef.current = [];
      cancelAnnotationsCommit();
      setReasoning("");
      resetStreamingBuffers();
      startTimer();
      requestStartedAtRef.current = performance.now();
      firstTokenRecordedRef.current = false;

      let assistantText = "";
      let reasoningText = "";
      const assistantId = `a-${++msgId.current}`;
      const abortController = new AbortController();
      abortRef.current = abortController;
      let reachedTerminalEvent = false;

      try {
        for await (const event of streamChat(sessionId, text, abortController.signal)) {
          switch (event.type) {
            case "text":
              if (!firstTokenRecordedRef.current) {
                firstTokenRecordedRef.current = true;
                recordPerformanceMetric(
                  "chat.first_token_ms",
                  performance.now() - requestStartedAtRef.current,
                  { surface: "webui" }
                );
              }
              assistantText += event.data;
              scheduleFlush(assistantText);
              break;
            case "tool_call": {
              const now = Date.now();
              annotationsRef.current.push({
                id: event.data.id,
                label: event.data.name,
                type: "call",
                startedAt: now,
              });
              // 活动工具 = 最后一个未结束的 call(若有)。
              activeToolRef.current = { name: event.data.name, startedAt: now };
              scheduleActiveToolCommit();
              scheduleAnnotationsCommit();
              break;
            }
            case "tool_result": {
              const existingIndex = annotationsRef.current.findIndex((item) => item.id === event.data.id);
              const now = Date.now();
              const startedAt = existingIndex >= 0
                ? annotationsRef.current[existingIndex].startedAt
                : undefined;
              const durationMs = startedAt !== undefined ? now - startedAt : undefined;
              if (durationMs !== undefined) {
                recordPerformanceMetric("chat.tool_duration_ms", durationMs, {
                  surface: "webui",
                  tool: event.data.name,
                  success: event.data.success,
                });
              }
              const result = {
                id: event.data.id,
                label: event.data.name,
                type: "result" as const,
                success: event.data.success,
                startedAt,
                durationMs,
                summary: event.data.success ? undefined : summarizeToolFailure(event.data.result),
              };
              if (existingIndex >= 0) annotationsRef.current[existingIndex] = result;
              else annotationsRef.current.push(result);
              // 工具结束:如果当前活动工具就是它,清空活动标记。
              if (activeToolRef.current?.name === event.data.name) {
                activeToolRef.current = null;
                scheduleActiveToolCommit();
              }
              scheduleAnnotationsCommit();
              break;
            }
            case "turn_summary":
              setTurnSummary(event.data);
              break;
            case "reasoning":
              reasoningText += event.data;
              scheduleReasoningFlush(reasoningText);
              break;
            case "done":
              reachedTerminalEvent = true;
              // Force-flush any in-flight annotation commit before the
              // reset below clears the array, so the panel sees the
              // final list and doesn't visually "lose" the last tool
              // tick that arrived < 1 frame before `done`.
              cancelAnnotationsCommit();
              settleRunningTools(i18n.t("runtime.toolIncomplete"));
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
              break;
            case "error":
              reachedTerminalEvent = true;
              cancelAnnotationsCommit();
              // Commit any reasoning still sitting in the coalescing
              // buffer — the frame that would have flushed it may never
              // fire now that the stream is over.
              flushReasoningSync();
              settleRunningTools(event.data);
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: i18n.t("runtime.error", { detail: event.data }), id: `e-${++msgId.current}` },
              ]);
              setTurnStatus("failed");
              abortRef.current = null;
              stopTimer();
              break;
          }
        }
        if (!reachedTerminalEvent) {
          flushReasoningSync();
          settleRunningTools(i18n.t("runtime.streamInterrupted"));
          setMessages((prev) => [
            ...prev,
            { role: "assistant", content: i18n.t("runtime.error", { detail: i18n.t("runtime.streamInterrupted") }), id: `e-${++msgId.current}` },
          ]);
          setTurnStatus("failed");
        }
      } catch (e) {
        if ((e as Error).name === "AbortError") return;
        cancelAnnotationsCommit();
        flushReasoningSync();
        settleRunningTools(String(e));
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: i18n.t("runtime.error", { detail: String(e) }), id: `e-${++msgId.current}` },
        ]);
        setTurnStatus("failed");
        abortRef.current = null;
        stopTimer();
      } finally {
        dispatchingRef.current = false;
        resetStreamingBuffers();
        setStreamingContent("");
        cancelAnnotationsCommit();
        abortRef.current = null;
        stopTimer();
      }
    },
    [streaming, sessionId, startTimer, stopTimer, scheduleFlush, scheduleReasoningFlush, flushReasoningSync, scheduleAnnotationsCommit, cancelAnnotationsCommit, scheduleActiveToolCommit, resetStreamingBuffers, settleRunningTools, summarizeToolFailure]
  );

  // Mirror the latest `send` binding into `sendRef` so the drain effect can
  // call it without taking `send` itself as a dep (which would force the
  // effect to re-run on every render — defeating the point of pinning it to
  // the streaming false-transition).
  useEffect(() => {
    sendRef.current = send;
  }, [send]);

  // Drain the next queued message whenever a turn ends. Declared AFTER the
  // `sendRef` mirror effect above so both run in the same commit with the
  // mirror first — otherwise the drain would call a stale `send` whose
  // closure still has `streaming=true` and would re-enqueue the message
  // instead of dispatching it.
  useEffect(() => {
    if (streaming) return;
    const queue = pendingQueueRef.current;
    if (queue.length === 0) return;
    const next = queue[0];
    const rest = queue.slice(1);
    pendingQueueRef.current = rest;
    setPendingQueue(rest);
    void sendRef.current(next);
  }, [streaming]);

  const stop = useCallback(async () => {
    await cancelChat(sessionId);
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    stopTimer();
    setTurnStatus("cancelled");
    // Capture whatever was last committed (not pending — that's been
    // flushed by the time stop runs synchronously after `abort`).
    const finalText = committedTextRef.current;
    if (finalText.trim()) {
      setMessages((prev) => [
        ...prev,
        {
          role: "assistant",
          content: finalText + `\n\n*[${i18n.t("runtime.cancelled")}]*`,
          id: `a-${++msgId.current}`,
        },
      ]);
    }
    // Commit any buffered reasoning before the buffer reset below clears
    // the refs — matches the pre-coalescing behavior where every chunk
    // had already landed in `reasoning` state by the time stop ran.
    flushReasoningSync();
    resetStreamingBuffers();
    setStreamingContent("");
    cancelAnnotationsCommit();
    settleRunningTools(i18n.t("runtime.cancelled"));
  }, [sessionId, stopTimer, flushReasoningSync, resetStreamingBuffers, cancelAnnotationsCommit, settleRunningTools]);

  // Remove a single queued message at `index`. Exposed to the panel so the
  // user can prune an item they regret before it gets dispatched.
  const removeFromQueue = useCallback((index: number) => {
    setPendingQueue((prev) => prev.filter((_, i) => i !== index));
  }, []);

  const retryLastTurn = useCallback(() => {
    const request = lastRequestRef.current;
    if (turnStatus !== "failed" || !request || dispatchingRef.current) return;
    void sendRef.current(request);
  }, [turnStatus]);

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
    send,
    stop,
  };
}
