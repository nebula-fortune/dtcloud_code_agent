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
      if (sendingRef.current || streaming || !text.trim()) return;

      sendingRef.current = true;

      const trimmed = text.trim();

      // ── 斜杠命令拦截 ──
      if (trimmed === "/clear") {
        setMessages([]);
        setCurrentAssistant("");
        setReasoning("");
        setToolAnnotations([]);
        setMessages([{ role: "assistant", content: "对话已清空。", id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (trimmed === "/help") {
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
      if (trimmed === "/webui") {
        window.open("http://localhost:1420", "_blank");
        setMessages((prev) => [...prev, { role: "assistant", content: "已在浏览器中打开 WebUI。", id: `sys-${++msgId.current}` }]);
        sendingRef.current = false;
        return;
      }
      if (trimmed === "/model" || trimmed.startsWith("/model ")) {
        const args = trimmed.replace("/model", "").trim();
        if (!args) {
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
            setMessages((prev) => [...prev, { role: "assistant", content: `获取模型信息失败: ${e}`, id: `sys-${++msgId.current}` }]);
          }
          sendingRef.current = false;
          return;
        }
        try {
          const result = await tauriSwitchModel(args);
          setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `${e}`, id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (trimmed === "/list-modules") {
        try {
          const modules = await tauriDtcloudListModules();
          const list = modules.map((m) => `- ${m.name} (${m.description || "无描述"})`).join("\n") || "暂无模块";
          setMessages((prev) => [...prev, { role: "assistant", content: `**DTCloud 模块列表：**\n\n${list}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `获取模块列表失败: ${e}`, id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (trimmed.startsWith("/create-module")) {
        const name = trimmed.replace("/create-module", "").trim();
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
        } catch {}
        try {
          const result = await tauriDtcloudCreateModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `创建模块失败: ${e}`, id: `sys-${++msgId.current}` }]);
        }
        sendingRef.current = false;
        return;
      }
      if (trimmed.startsWith("/delete-module")) {
        const name = trimmed.replace("/delete-module", "").trim();
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: "用法: `/delete-module <模块技术名>`", id: `sys-${++msgId.current}` }]);
          sendingRef.current = false;
          return;
        }
        try {
          const result = await tauriDtcloudDeleteModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: `✓ ${result}`, id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: `删除模块失败: ${e}`, id: `sys-${++msgId.current}` }]);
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
              sendingRef.current = false;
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
              sendingRef.current = false;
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
        sendingRef.current = false;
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
    sendingRef.current = false;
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
