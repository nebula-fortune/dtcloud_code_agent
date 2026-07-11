import { useState, useRef, useCallback, useEffect } from "react";
import {
  tauriChatSend,
  tauriChatCancel,
  tauriChatHistory,
  onChatEvent,
  tauriReadFile,
} from "../lib/tauri";
import type { Message, ToolAnnotation, ChatEvent } from "../types";

export function useChat() {
  const [messages, setMessages] = useState<Message[]>([]);
  const [streaming, setStreaming] = useState(false);
  const [historyLoading, setHistoryLoading] = useState(true);
  const [currentAssistant, setCurrentAssistant] = useState("");
  const [reasoning, setReasoning] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [elapsed, setElapsed] = useState(0);
  const msgId = useRef(0);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startTimeRef = useRef(0);
  const unlistenRef = useRef<(() => void) | null>(null);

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

  useEffect(() => {
    const loadHistory = async () => {
      try {
        const history = await tauriChatHistory();
        const msgs: Message[] = [];
        let id = 0;
        for (const msg of history) {
          if (msg.content.trim()) {
            const role = msg.role === "user" || msg.role === "assistant" ? msg.role : "tool";
            msgs.push({ role, content: msg.content, id: `h-${++id}` });
          }
        }
        if (msgs.length > 0) {
          msgId.current = msgs.length;
          setMessages(msgs);
        }
      } catch {
      } finally {
        setHistoryLoading(false);
      }
    };
    loadHistory();
    return () => {
      stopTimer();
      if (unlistenRef.current) unlistenRef.current();
    };
  }, [stopTimer]);

  const send = useCallback(
    async (text: string, contextFiles?: string[]) => {
      if (streaming || !text.trim()) return;

      let fullMessage = text;
      if (contextFiles && contextFiles.length > 0) {
        for (const filePath of contextFiles) {
          try {
            const content = await tauriReadFile(filePath);
            const fileName = filePath.split("/").pop() || filePath;
            fullMessage += `\n\n--- ${fileName} ---\n${content}`;
          } catch {}
        }
      }

      const userMsg: Message = {
        role: "user",
        content: text,
        id: `u-${++msgId.current}`,
      };
      setMessages((prev) => [...prev, userMsg]);
      setStreaming(true);
      setCurrentAssistant("");
      setReasoning("");
      setToolAnnotations([]);
      startTimer();

      let assistantText = "";
      const assistantId = `a-${++msgId.current}`;
      const annotations: ToolAnnotation[] = [];

      try {
        const unlisten = await onChatEvent((event: ChatEvent) => {
          switch (event.event_type) {
            case "text":
              assistantText += event.data;
              setCurrentAssistant(assistantText);
              break;
            case "tool_call": {
              const toolData = JSON.parse(event.data);
              annotations.push({ label: toolData.name, type: "call" });
              setToolAnnotations([...annotations]);
              break;
            }
            case "tool_result": {
              const toolData = JSON.parse(event.data);
              annotations.push({
                label: toolData.name,
                type: "result",
                success: toolData.success,
              });
              setToolAnnotations([...annotations]);
              break;
            }
            case "done":
              if (assistantText.trim()) {
                setMessages((prev) => [
                  ...prev,
                  { role: "assistant", content: assistantText, id: assistantId },
                ]);
              }
              setCurrentAssistant("");
              setReasoning("");
              setToolAnnotations([]);
              setStreaming(false);
              stopTimer();
              if (unlistenRef.current) {
                unlistenRef.current();
                unlistenRef.current = null;
              }
              break;
            case "error":
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: `错误: ${event.data}`, id: `e-${++msgId.current}` },
              ]);
              setStreaming(false);
              stopTimer();
              if (unlistenRef.current) {
                unlistenRef.current();
                unlistenRef.current = null;
              }
              break;
          }
        });
        unlistenRef.current = unlisten;

        await tauriChatSend(fullMessage);
      } catch (e) {
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: `错误: ${e}`, id: `e-${++msgId.current}` },
        ]);
        setStreaming(false);
        stopTimer();
        if (unlistenRef.current) {
          unlistenRef.current();
          unlistenRef.current = null;
        }
      }
    },
    [streaming, startTimer, stopTimer]
  );

  const stop = useCallback(async () => {
    await tauriChatCancel().catch(() => {});
    setStreaming(false);
    stopTimer();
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
    setReasoning("");
    setToolAnnotations([]);
    if (unlistenRef.current) {
      unlistenRef.current();
      unlistenRef.current = null;
    }
  }, [currentAssistant, stopTimer]);

  return {
    messages,
    streaming,
    historyLoading,
    currentAssistant,
    reasoning,
    toolAnnotations,
    elapsed,
    formatElapsed,
    send,
    stop,
  };
}
