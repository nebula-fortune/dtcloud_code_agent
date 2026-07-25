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
  useEffect(() => {
    return () => {
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = null;
      }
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
      setReasoning("");
      resetStreamingBuffers();
      startTimer();

      let assistantText = "";
      const assistantId = `a-${++msgId.current}`;
      const annotations: ToolAnnotation[] = [];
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
              annotations.push({ label: event.data.name, type: "call" });
              setToolAnnotations([...annotations]);
              break;
            case "tool_result":
              annotations.push({
                label: event.data.name,
                type: "result",
                success: event.data.success,
              });
              setToolAnnotations([...annotations]);
              break;
            case "reasoning":
              setReasoning((prev) => prev + event.data);
              break;
            case "done":
              if (assistantText.trim()) {
                setMessages((prev) => [
                  ...prev,
                  { role: "assistant", content: assistantText, id: assistantId },
                ]);
              }
              resetStreamingBuffers();
              setStreamingContent("");
              setToolAnnotations([]);
              setReasoning("");
              setStreaming(false);
              abortRef.current = null;
              stopTimer();
              break;
            case "error":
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
        setToolAnnotations([]);
        abortRef.current = null;
        stopTimer();
      }
    },
    [streaming, sessionId, startTimer, stopTimer, scheduleFlush, resetStreamingBuffers]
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
    setToolAnnotations([]);
  }, [sessionId, stopTimer, resetStreamingBuffers]);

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