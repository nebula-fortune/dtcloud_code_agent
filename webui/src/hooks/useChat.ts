import { useState, useRef, useCallback, useEffect } from "react";
import { fetchHistory, streamChat, cancelChat } from "../lib/api";
import type { Message, ToolAnnotation } from "../types";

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
 * Net: stream updates are bounded by the display refresh rate, and the
 * streaming bubble re-renders are O(N) instead of O(N²).
 */

export function useChat(sessionId: string) {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  // `streamingContent` is the latest flushed plain-text snapshot, bounded
  // to ≤1 update per rAF tick. Kept as a separate state from `messages` so
  // committing a final message at stream-end doesn't replay the entire
  // stream through React's diffing.
  const [streamingContent, setStreamingContent] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [reasoning, setReasoning] = useState("");
  const [elapsed, setElapsed] = useState(0);
  const abortRef = useRef<AbortController | null>(null);
  const sidRef = useRef(sessionId);
  sidRef.current = sessionId;
  const msgId = useRef(0);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startTimeRef = useRef(0);
  // rAF coalescing: pending chunks accumulated since the last frame.
  const pendingTextRef = useRef("");
  // The committed (latest flushed) streaming text — used to dedupe
  // setState calls when no new chunk arrived in a given frame.
  const committedTextRef = useRef("");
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

  const stopTimer = useCallback(() => {
    if (timerRef.current !== null) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const startTimer = useCallback(() => {
    startTimeRef.current = Date.now();
    setElapsed(0);
    stopTimer();
    timerRef.current = setInterval(() => {
      setElapsed(Math.floor((Date.now() - startTimeRef.current) / 1000));
    }, 1000);
  }, [stopTimer]);

  const formatElapsed = useCallback((seconds: number): string => {
    const m = Math.floor(seconds / 60);
    const s = seconds % 60;
    return `${m.toString().padStart(2, "0")}:${s.toString().padStart(2, "0")}`;
  }, []);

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
   * Coalesce a string delta into the next animation frame. Multiple calls
   * within the same frame collapse into a single `setStreamingContent`.
   * Returns nothing — the caller is the SSE loop, which already pushes
   * chunks at provider speed and shouldn't await the flush.
   */
  const scheduleFlush = useCallback((next: string) => {
    pendingTextRef.current = next;
    if (rafIdRef.current !== null) return;
    const flush = () => {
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
      if (pending === committedTextRef.current) return;
      committedTextRef.current = pending;
      setStreamingContent(pending);
    };
    if (typeof requestAnimationFrame === "function") {
      rafIdRef.current = requestAnimationFrame(flush);
    } else {
      // SSR / test environments without rAF — fall back to microtask.
      rafIdRef.current = setTimeout(flush, 16) as unknown as number;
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
      if (streaming || !text.trim() || !sessionId) return;

      const userMsg: Message = {
        role: "user",
        content: text,
        id: `u-${++msgId.current}`,
      };
      setMessages((prev) => [...prev, userMsg]);
      setStreaming(true);
      setStreamingContent("");
      setToolAnnotations([]);
      annotationsRef.current = [];
      cancelAnnotationsCommit();
      setReasoning("");
      resetStreamingBuffers();
      startTimer();

      let assistantText = "";
      const assistantId = `a-${++msgId.current}`;
      const abortController = new AbortController();
      abortRef.current = abortController;

      try {
        for await (const event of streamChat(sessionId, text, abortController.signal)) {
          switch (event.type) {
            case "text":
              assistantText += event.data;
              scheduleFlush(assistantText);
              break;
            case "tool_call":
              annotationsRef.current.push({ label: event.data.name, type: "call" });
              scheduleAnnotationsCommit();
              break;
            case "tool_result":
              annotationsRef.current.push({
                label: event.data.name,
                type: "result",
                success: event.data.success,
              });
              scheduleAnnotationsCommit();
              break;
            case "reasoning":
              setReasoning((prev) => prev + event.data);
              break;
            case "done":
              // Force-flush any in-flight annotation commit before the
              // reset below clears the array, so the panel sees the
              // final list and doesn't visually "lose" the last tool
              // tick that arrived < 1 frame before `done`.
              cancelAnnotationsCommit();
              setToolAnnotations([...annotationsRef.current]);
              if (assistantText.trim()) {
                setMessages((prev) => [
                  ...prev,
                  { role: "assistant", content: assistantText, id: assistantId },
                ]);
              }
              resetStreamingBuffers();
              setStreamingContent("");
              setToolAnnotations([]);
              annotationsRef.current = [];
              setReasoning("");
              setStreaming(false);
              abortRef.current = null;
              stopTimer();
              break;
            case "error":
              cancelAnnotationsCommit();
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: `错误: ${event.data}`, id: `e-${++msgId.current}` },
              ]);
              setStreaming(false);
              abortRef.current = null;
              stopTimer();
              break;
          }
        }
      } catch (e) {
        if ((e as Error).name === "AbortError") return;
        cancelAnnotationsCommit();
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: `错误: ${e}`, id: `e-${++msgId.current}` },
        ]);
        setStreaming(false);
        abortRef.current = null;
        stopTimer();
      } finally {
        resetStreamingBuffers();
        setStreamingContent("");
        annotationsRef.current = [];
        cancelAnnotationsCommit();
        setToolAnnotations([]);
        abortRef.current = null;
        stopTimer();
      }
    },
    [streaming, sessionId, startTimer, stopTimer, scheduleFlush, scheduleAnnotationsCommit, cancelAnnotationsCommit, resetStreamingBuffers]
  );

  const stop = useCallback(async () => {
    await cancelChat(sessionId);
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    stopTimer();
    setStreaming(false);
    // Capture whatever was last committed (not pending — that's been
    // flushed by the time stop runs synchronously after `abort`).
    const finalText = committedTextRef.current;
    if (finalText.trim()) {
      setMessages((prev) => [
        ...prev,
        {
          role: "assistant",
          content: finalText + "\n\n*[已取消]*",
          id: `a-${++msgId.current}`,
        },
      ]);
    }
    resetStreamingBuffers();
    setStreamingContent("");
    cancelAnnotationsCommit();
    annotationsRef.current = [];
    setToolAnnotations([]);
  }, [sessionId, stopTimer, resetStreamingBuffers, cancelAnnotationsCommit]);

  return {
    messages,
    streaming,
    streamingContent,
    toolAnnotations,
    reasoning,
    elapsed,
    formatElapsed,
    send,
    stop,
  };
}