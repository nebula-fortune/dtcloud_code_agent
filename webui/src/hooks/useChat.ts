import { useState, useRef, useCallback, useEffect } from "react";
import { fetchHistory, streamChat, cancelChat } from "../lib/api";
import type { Message, ToolAnnotation } from "../types";

export function useChat(sessionId: string) {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  const [currentAssistant, setCurrentAssistant] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [reasoning, setReasoning] = useState("");
  const [elapsed, setElapsed] = useState(0);
  const abortRef = useRef<AbortController | null>(null);
  const sidRef = useRef(sessionId);
  sidRef.current = sessionId;
  const msgId = useRef(0);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startTimeRef = useRef(0);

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
      abortRef.current?.abort();
      if (sidRef.current) {
        cancelChat(sidRef.current).catch(() => {});
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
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
      setCurrentAssistant("");
      setToolAnnotations([]);
      setReasoning("");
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
              setCurrentAssistant(assistantText);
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
              setCurrentAssistant("");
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
        setStreaming(false);
        setCurrentAssistant("");
        setToolAnnotations([]);
        abortRef.current = null;
        stopTimer();
      }
    },
    [streaming, sessionId, startTimer, stopTimer]
  );

  const stop = useCallback(async () => {
    await cancelChat(sessionId);
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    stopTimer();
    setStreaming(false);
    if (currentAssistant.trim()) {
      setMessages((prev) => [
        ...prev,
        {
          role: "assistant",
          content: currentAssistant + "\n\n*[已取消]*",
          id: `a-${++msgId.current}`,
        },
      ]);
    }
    setCurrentAssistant("");
    setToolAnnotations([]);
  }, [currentAssistant, sessionId, stopTimer]);

  return {
    messages,
    streaming,
    currentAssistant,
    toolAnnotations,
    reasoning,
    elapsed,
    formatElapsed,
    send,
    stop,
  };
}
