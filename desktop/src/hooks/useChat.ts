import { useState, useRef, useCallback, useEffect } from "react";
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
        setMessages([{ role: "assistant", content: "对话已清空。", id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (cmd === "/help") {
        const helpText = `**可用命令：**

- \`/clear\` — 清空对话历史
- \`/help\` — 查看帮助信息
- \`/compact\` — 压缩对话历史（桌面端自动管理）
- \`/mode\` — 查看/切换执行模式 (plan/build/auto/yolo)
- \`/model\` — 查看/切换模型（支持 provider/model 格式）
- \`/bg <任务>\` — 后台执行任务（CLI 专属）
- \`/distill\` — 自动技能提炼（CLI 专属）
- \`/webui\` — 在浏览器中打开 WebUI
- \`/create-module <名称>\` — 创建 DTCloud 模块
- \`/delete-module <名称>\` — 删除 DTCloud 模块
- \`/list-modules\` — 列出所有 DTCloud 模块`;
        setMessages((prev) => [...prev, { role: "assistant", content: helpText, id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (cmd === "/webui") {
        window.open("http://localhost:1420", "_blank");
        setMessages((prev) => [...prev, { role: "assistant", content: "已在浏览器中打开 WebUI。", id: `sys-${++msgId.current}` }]);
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
              content: `**当前模型:** ${config.defaultModel}\n\n**可用提供商及模型：**\n\n${lines}\n\n用法: \`/model <提供商/模型>\` 切换`,
              id: `sys-${++msgId.current}`,
            }]);
          } catch (e) {
            setMessages((prev) => [...prev, { role: "assistant", content: `获取模型信息失败: ${formatError(e)}`, id: `sys-${++msgId.current}` }]);
          }
          sendingRef.current = false;
          return;
        }
        try {
          const result = await tauriSwitchModel(arg);
          setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: formatError(e), id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (cmd === "/list-modules") {
        try {
          const modules = await tauriDtcloudListModules();
          const list = modules.map((m) => `- ${m.name} (${m.description || "无描述"})`).join("\n") || "暂无模块";
          setMessages((prev) => [...prev, { role: "assistant", content: `**DTCloud 模块列表：**\n\n${list}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `获取模块列表失败: ${formatError(e)}`, id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (cmd === "/create-module") {
        const name = arg;
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: "用法: `/create-module <模块技术名>`\n例如: `/create-module library_book`", id: `sys-${++msgId.current}` }]);
          sendingRef.current = false;
          return;
        }
        // 先检查 DTCloud 环境
        try {
          const env = await tauriCheckDtcloudEnvironment();
          if (!env.dtcloud_installed) {
            setMessages((prev) => [...prev, { role: "assistant", content: "⚠ DTCloud 框架未安装，无法创建模块。\n\n请先调用 `setup_dtcloud_framework` 命令：\n- 已有框架：`setup_dtcloud_framework(mode=\"config\", path=\"...\")`\n- 自动安装：`setup_dtcloud_framework(mode=\"auto\")`\n- 暂时跳过：`setup_dtcloud_framework(mode=\"skip\")`", id: `sys-${++msgId.current}` }]);
            sendingRef.current = false;
            return;
          }
        } catch (e) {
          console.warn("[useChat] check dtcloud env failed", e);
        }
        try {
          const result = await tauriDtcloudCreateModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `创建模块失败: ${formatError(e)}`, id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (cmd === "/delete-module") {
        const name = arg;
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: "用法: `/delete-module <模块技术名>`", id: `sys-${++msgId.current}` }]);
          sendingRef.current = false;
          return;
        }
        try {
          const result = await tauriDtcloudDeleteModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `删除模块失败: ${formatError(e)}`, id: `sys-${++msgId.current}` }]);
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
            fullMessage += `\n\n--- ${filePath} (读取失败) ---\n`;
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
                annotations.push({ label: toolData.name || "工具调用", type: "call" });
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
                  label: toolData.name || "工具结果",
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
                { role: "assistant", content: `错误: ${event.data}`, id: `e-${++msgId.current}` },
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
          { role: "assistant", content: `错误: ${formatError(e)}`, id: `e-${++msgId.current}` },
        ]);
        cleanupStream();
      }
    },
    [startTimer, cleanupStream]
  );

  // stop：从 assistantTextRef 读取最新流式文本（不依赖 currentAssistant 闭包）。
  const stop = useCallback(async () => {
    await tauriChatCancel().catch(() => {});
    const partial = assistantTextRef.current;
    cleanupStream(() => (partial.trim() ? `${partial}\n\n*[已取消]*` : null));
  }, [cleanupStream]);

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
