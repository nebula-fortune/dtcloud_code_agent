import { useState, useRef, useCallback, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
  tauriChatSend,
  tauriChatCancel,
  tauriChatHistory,
  onChatEvent,
  tauriReadFile,
  tauriGetModelConfig,
  tauriSwitchModel,
  tauriCheckDtcloudEnvironment,
  tauriDtcloudCreateModule,
  tauriDtcloudDeleteModule,
  tauriDtcloudListModules,
} from "../lib/tauri";
import { formatError } from "../lib/utils";
import type { Message, ToolAnnotation, ChatEvent } from "../types";

export function useChat() {
  const { t } = useTranslation();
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
  // React state 更新是异步的，单独用 ref 防止同一事件循环内重复发起请求。
  const sendingRef = useRef(false);
  // streamingRef / assistantTextRef：让 stop() 等回调始终读取最新值，依赖稳定。
  const streamingRef = useRef(false);
  const assistantTextRef = useRef("");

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
    streamingRef.current = streaming;
  }, [streaming]);

  // 统一的流式会话清理：done / error / catch / stop 都调用它，避免重复粘贴且互斥不严的 bug。
  // `assistantFinal`：若提供，则把该文本作为 assistant 消息落库（用于 stop 场景追加 *[已取消]*）。
  const cleanupStream = useCallback((assistantFinal?: () => string | null) => {
    if (assistantFinal) {
      const finalText = assistantFinal();
      if (finalText && finalText.trim()) {
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: finalText, id: `a-${++msgId.current}` },
        ]);
      }
    }
    setCurrentAssistant("");
    assistantTextRef.current = "";
    setReasoning("");
    setToolAnnotations([]);
    setStreaming(false);
    streamingRef.current = false;
    stopTimer();
    if (unlistenRef.current) {
      unlistenRef.current();
      unlistenRef.current = null;
    }
    sendingRef.current = false;
  }, [stopTimer]);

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
          // 用累计 id 而非 msgs.length，避免后续过滤导致 id 复用
          msgId.current = id;
          setMessages(msgs);
        }
      } catch (e) {
        console.warn("[useChat] loadHistory failed", e);
      } finally {
        setHistoryLoading(false);
      }
    };
    loadHistory();
    return () => {
      stopTimer();
      unlistenRef.current?.();
      unlistenRef.current = null;
    };
  }, [stopTimer]);

  const send = useCallback(
    async (text: string, contextFiles?: string[]) => {
      if (sendingRef.current || streamingRef.current || !text.trim()) return;

      sendingRef.current = true;

      const trimmed = text.trim();

      // ── 斜杠命令拦截（用 split 精确匹配命令名，避免 /modeling 等被 /model 误伤）──
      const parts = trimmed.split(/\s+/);
      const cmd = parts[0];
      const arg = parts.slice(1).join(" ");

      if (cmd === "/clear") {
        setMessages([]);
        setCurrentAssistant("");
        assistantTextRef.current = "";
        setReasoning("");
        setToolAnnotations([]);
        setMessages([{ role: "assistant", content: t("chat.cmd.clear.done"), id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (cmd === "/help") {
        const helpText = `${t("chat.cmd.help.title")}

- ${t("chat.cmd.help.clear")}
- ${t("chat.cmd.help.help")}
- ${t("chat.cmd.help.compact")}
- ${t("chat.cmd.help.mode")}
- ${t("chat.cmd.help.model")}
- ${t("chat.cmd.help.bg")}
- ${t("chat.cmd.help.distill")}
- ${t("chat.cmd.help.webui")}
- ${t("chat.cmd.help.createModule")}
- ${t("chat.cmd.help.deleteModule")}
- ${t("chat.cmd.help.listModules")}`;
        setMessages((prev) => [...prev, { role: "assistant", content: helpText, id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (cmd === "/webui") {
        window.open("http://localhost:1420", "_blank");
        setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.webui.done"), id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (cmd === "/model") {
        if (!arg) {
          try {
            const config = await tauriGetModelConfig();
            const lines = config.providers.map((p) => {
              const marker = p.name === config.defaultModel ? " ●" : "";
              const models = [p.model, ...p.models.filter((m) => m !== p.model)].join(", ");
              return `- **${p.name}**${marker}: ${models}`;
            }).join("\n");
            setMessages((prev) => [...prev, {
              role: "assistant",
              content: `${t("chat.cmd.model.current", { model: config.defaultModel })}\n\n${t("chat.cmd.model.availableTitle")}\n\n${lines}\n\n${t("chat.cmd.model.usage")}`,
              id: `sys-${++msgId.current}`,
            }]);
          } catch (e) {
            setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.model.fetchFailed", { error: formatError(e) }), id: `sys-${++msgId.current}` }]);
          }
          sendingRef.current = false;
          return;
        }
        try {
          const result = await tauriSwitchModel(arg);
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.model.switched", { result }), id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: formatError(e), id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (cmd === "/list-modules") {
        try {
          const modules = await tauriDtcloudListModules();
          const list = modules.map((m) => `- ${m.name} (${m.description || t("chat.cmd.listModules.noDesc")})`).join("\n") || t("chat.cmd.listModules.empty");
          setMessages((prev) => [...prev, { role: "assistant", content: `${t("chat.cmd.listModules.title")}\n\n${list}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.listModules.fetchFailed", { error: formatError(e) }), id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (cmd === "/create-module") {
        const name = arg;
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.createModule.usage"), id: `sys-${++msgId.current}` }]);
          sendingRef.current = false;
          return;
        }
        // 先检查 DTCloud 环境
        try {
          const env = await tauriCheckDtcloudEnvironment();
          if (!env.dtcloud_installed) {
            setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.createModule.frameworkMissing"), id: `sys-${++msgId.current}` }]);
            sendingRef.current = false;
            return;
          }
        } catch (e) {
          console.warn("[useChat] check dtcloud env failed", e);
        }
        try {
          const result = await tauriDtcloudCreateModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.createModule.created", { result }), id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.createModule.createFailed", { error: formatError(e) }), id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (cmd === "/delete-module") {
        const name = arg;
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.deleteModule.usage"), id: `sys-${++msgId.current}` }]);
          sendingRef.current = false;
          return;
        }
        try {
          const result = await tauriDtcloudDeleteModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.deleteModule.deleted", { result }), id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.deleteModule.deleteFailed", { error: formatError(e) }), id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }

      let fullMessage = text;
      if (contextFiles && contextFiles.length > 0) {
        for (const filePath of contextFiles) {
          try {
            const content = await tauriReadFile(filePath);
            const fileName = filePath.split("/").pop() || filePath;
            fullMessage += `\n\n--- ${fileName} ---\n${content}`;
          } catch (e) {
            // 上下文文件读取失败：在消息里附提示，让用户知道附带失败
            console.warn("[useChat] read context file failed", filePath, e);
            fullMessage += `\n\n--- ${filePath} ${t("chat.readFileFailed")} ---\n`;
          }
        }
      }

      const userMsg: Message = {
        role: "user",
        content: text,
        id: `u-${++msgId.current}`,
      };
      setMessages((prev) => [...prev, userMsg]);
      setStreaming(true);
      streamingRef.current = true;
      setCurrentAssistant("");
      assistantTextRef.current = "";
      setReasoning("");
      setToolAnnotations([]);
      startTimer();

      const annotations: ToolAnnotation[] = [];

      try {
        const unlisten = await onChatEvent((event: ChatEvent) => {
          switch (event.event_type) {
            case "text":
              assistantTextRef.current += event.data;
              setCurrentAssistant(assistantTextRef.current);
              break;
            case "reasoning":
              setReasoning((prev) => prev + event.data);
              break;
            case "tool_call": {
              try {
                const toolData = JSON.parse(event.data) as { name?: string };
                annotations.push({ label: toolData.name || t("chat.streaming.toolCall"), type: "call" });
                setToolAnnotations([...annotations]);
              } catch {
                // 后端异常数据不应中断整个流式会话。
              }
              break;
            }
            case "tool_result": {
              try {
                const toolData = JSON.parse(event.data) as { name?: string; success?: boolean };
                annotations.push({
                  label: toolData.name || t("chat.streaming.toolResult"),
                  type: "result",
                  success: toolData.success,
                });
                setToolAnnotations([...annotations]);
              } catch {
                // 后端异常数据不应中断整个流式会话。
              }
              break;
            }
            case "done":
              cleanupStream(() => assistantTextRef.current || null);
              break;
            case "error":
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: t("chat.errorPrefix", { error: event.data }), id: `e-${++msgId.current}` },
              ]);
              cleanupStream();
              break;
          }
        });
        unlistenRef.current = unlisten;

        await tauriChatSend(fullMessage);
      } catch (e) {
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: t("chat.errorPrefix", { error: formatError(e) }), id: `e-${++msgId.current}` },
        ]);
        cleanupStream();
      }
    },
    [startTimer, cleanupStream, t]
  );

  // stop：从 assistantTextRef 读取最新流式文本（不依赖 currentAssistant 闭包）。
  const stop = useCallback(async () => {
    await tauriChatCancel().catch(() => {});
    const partial = assistantTextRef.current;
    cleanupStream(() => (partial.trim() ? `${partial}\n\n${t("chat.cancelled")}` : null));
  }, [cleanupStream, t]);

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
