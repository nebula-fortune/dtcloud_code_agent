import { useState, useRef, useCallback, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { isTurnActive, type TurnStatus } from "@dtcloud/shared-ui/types/turn";
import { formatSlashCommandHelp } from "@dtcloud/shared-ui/lib/slashCommands";
import { fileReferencesIn } from "@dtcloud/shared-ui/lib/fileReferences";
import {
  tauriChatSend,
  tauriChatCancel,
  onChatEvent,
  tauriReadFile,
  tauriGetModelConfig,
  tauriSwitchModel,
  tauriCheckDtcloudEnvironment,
  tauriDtcloudCreateModule,
  tauriDtcloudDeleteModule,
  tauriDtcloudListModules,
  tauriQaLookup,
  tauriQaRecordPending,
  tauriWorkspaceFingerprint,
} from "../lib/tauri";
import { formatError } from "../lib/utils";
import { pathBasename } from "../lib/path";
import type { AppMode, Message, PlanArtifact, ToolAnnotation, ChatEvent, TurnSummary } from "../types";

interface SendOptions {
  mode?: AppMode;
  expectedWorkspaceFingerprint?: string;
}

export function useChat(mode: AppMode = "build", onModeChange?: (mode: AppMode) => void) {
  const { t, i18n } = useTranslation();
  const [messages, setMessages] = useState<Message[]>([]);
  const [turnStatus, setTurnStatus] = useState<TurnStatus | null>(null);
  const streaming = isTurnActive(turnStatus);
  const [currentAssistant, setCurrentAssistant] = useState("");
  const [reasoning, setReasoning] = useState("");
  const [toolAnnotations, setToolAnnotations] = useState<ToolAnnotation[]>([]);
  const [turnSummary, setTurnSummary] = useState<TurnSummary | null>(null);
  const [planArtifact, setPlanArtifact] = useState<PlanArtifact | null>(null);
  const [elapsed, setElapsed] = useState(0);
  const [pendingQueue, setPendingQueue] = useState<string[]>([]);
  const [idleVersion, setIdleVersion] = useState(0);
  const msgId = useRef(0);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startTimeRef = useRef(0);
  const unlistenRef = useRef<(() => void) | null>(null);
  // React state 更新是异步的，单独用 ref 防止同一事件循环内重复发起请求。
  const sendingRef = useRef(false);
  // streamingRef / assistantTextRef：让 stop() 等回调始终读取最新值，依赖稳定。
  const streamingRef = useRef(false);
  const assistantTextRef = useRef("");
  // rAF 合帧：text delta 先累积进 pendingTextRef，每帧最多一次 setCurrentAssistant，
  // 避免每个 chunk 都触发 ChatPanel 重渲 + 全量 renderMarkdown（O(N²)）。
  const pendingTextRef = useRef("");
  // reasoning delta 同理合帧，避免高频思考过程输出每 chunk 都 setState
  const pendingReasoningRef = useRef("");
  const rafIdRef = useRef<number | null>(null);
  // 卸载标志：rAF 回调在卸载后才触发时直接 no-op，避免对游离实例 setState。
  const isMountedRef = useRef(true);
  const pendingQueueRef = useRef<string[]>([]);
  const sendRef = useRef<(text: string, contextFiles?: string[], options?: SendOptions) => Promise<void>>(async () => {});
  const lastRequestRef = useRef<{ text: string; contextFiles?: string[] } | null>(null);

  useEffect(() => {
    pendingQueueRef.current = pendingQueue;
  }, [pendingQueue]);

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

  // 取消未执行的合帧 flush 并清空缓冲。流结束/取消/卸载时都必须调用，
  // 否则已排队的 rAF 会用过期文本覆盖清空后的 currentAssistant。
  const cancelPendingFlush = useCallback(() => {
    if (rafIdRef.current !== null) {
      cancelAnimationFrame(rafIdRef.current);
      rafIdRef.current = null;
    }
    pendingTextRef.current = "";
    pendingReasoningRef.current = "";
  }, []);

  // text/reasoning delta 合帧：同一帧内多个 chunk 合并成一次 setState。
  const scheduleFlush = useCallback(() => {
    if (rafIdRef.current !== null) return;
    rafIdRef.current = requestAnimationFrame(() => {
      rafIdRef.current = null;
      if (!isMountedRef.current) return;
      setCurrentAssistant(pendingTextRef.current);
      if (pendingReasoningRef.current) {
        setReasoning(pendingReasoningRef.current);
      }
    });
  }, []);

  const markIdle = useCallback(() => {
    sendingRef.current = false;
    setIdleVersion((version) => version + 1);
  }, []);

  const failRunningTools = useCallback((summary: string) => {
    const finishedAt = Date.now();
    setToolAnnotations((current) => current.map((annotation) => (
      annotation.type === "result" ? annotation : {
        ...annotation,
        type: "result",
        success: false,
        durationMs: annotation.startedAt === undefined
          ? undefined
          : Math.max(0, finishedAt - annotation.startedAt),
        summary,
      }
    )));
  }, []);

  // 统一的流式会话清理：done / error / catch / stop 都调用它，避免重复粘贴且互斥不严的 bug。
  // `assistantFinal`：若提供，则把该文本作为 assistant 消息落库（用于 stop 场景追加 *[已取消]*）。
  const cleanupStream = useCallback((status: TurnStatus, assistantFinal?: () => string | null) => {
    cancelPendingFlush();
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
    setTurnStatus(status);
    streamingRef.current = false;
    stopTimer();
    if (unlistenRef.current) {
      unlistenRef.current();
      unlistenRef.current = null;
    }
    markIdle();
  }, [stopTimer, cancelPendingFlush, markIdle]);

  // 卸载清理：停计时器、取消未执行的合帧 flush、注销流式监听。
  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
      stopTimer();
      cancelPendingFlush();
      unlistenRef.current?.();
      unlistenRef.current = null;
    };
  }, [stopTimer, cancelPendingFlush]);

  const send = useCallback(
    async (text: string, contextFiles?: string[], options?: SendOptions) => {
      const trimmed = text.trim();
      const requestMode = options?.mode ?? mode;
      if (!trimmed) return;
      if (streamingRef.current) {
        setPendingQueue((prev) => {
          const next = [...prev, trimmed];
          pendingQueueRef.current = next;
          return next;
        });
        return;
      }
      if (sendingRef.current) return;

      sendingRef.current = true;

      // ── 斜杠命令拦截（用 split 精确匹配命令名，避免 /modeling 等被 /model 误伤）──
      const parts = trimmed.split(/\s+/);
      const cmd = parts[0];
      const arg = parts.slice(1).join(" ");

      if (cmd === "/clear") {
        setMessages([]);
        setTurnStatus(null);
        setCurrentAssistant("");
        assistantTextRef.current = "";
        setReasoning("");
        setToolAnnotations([]);
        setTurnSummary(null);
        setPlanArtifact(null);
        setPendingQueue([]);
        pendingQueueRef.current = [];
        setMessages([{ role: "assistant", content: t("chat.cmd.clear.done"), id: `sys-${++msgId.current}` }]);
        markIdle();
        return;
      }
      if (cmd === "/help") {
        const helpText = `${t("chat.cmd.help.title")}\n\n${formatSlashCommandHelp("desktop", i18n.language)}`;
        setMessages((prev) => [...prev, { role: "assistant", content: helpText, id: `sys-${++msgId.current}` }]);
        markIdle();
        return;
      }
      if (cmd === "/webui") {
        window.open("http://localhost:1420", "_blank");
        setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.webui.done"), id: `sys-${++msgId.current}` }]);
        markIdle();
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
          markIdle();
          return;
        }
        try {
          const result = await tauriSwitchModel(arg);
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.model.switched", { result }), id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: formatError(e), id: `sys-${++msgId.current}` }]);
        }
        markIdle();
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
        markIdle();
        return;
      }
      if (cmd === "/create-module") {
        const name = arg;
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.createModule.usage"), id: `sys-${++msgId.current}` }]);
          markIdle();
          return;
        }
        // 先检查 DTCloud 环境
        try {
          const env = await tauriCheckDtcloudEnvironment();
          if (!env.dtcloud_installed) {
            setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.createModule.frameworkMissing"), id: `sys-${++msgId.current}` }]);
            markIdle();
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
        markIdle();
        return;
      }
      if (cmd === "/delete-module") {
        const name = arg;
        if (!name) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.deleteModule.usage"), id: `sys-${++msgId.current}` }]);
          markIdle();
          return;
        }
        try {
          const result = await tauriDtcloudDeleteModule(name);
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.deleteModule.deleted", { result }), id: `sys-${++msgId.current}` }]);
        } catch (e) {
          setMessages((prev) => [...prev, { role: "assistant", content: t("chat.cmd.deleteModule.deleteFailed", { error: formatError(e) }), id: `sys-${++msgId.current}` }]);
        }
        markIdle();
        return;
      }

      // 本地问答库拦截已移到 userMsg 显示之后（见下方），此处仅保留 contextFiles 拼接

      let fullMessage = text;
      if (contextFiles && contextFiles.length > 0) {
        for (const filePath of contextFiles) {
          try {
            const content = await tauriReadFile(filePath);
            const fileName = pathBasename(filePath);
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

      // ── 本地问答库拦截（不走大模型）──
      // user 气泡已显示，现在查本地库：
      //   命中 → 直接追加 AI 回复并结束（不进 streaming，零延迟零成本）
      //   未命中 → 记录到 pending 收集，继续走下面的大模型流程
      // 仅当无附带文件时拦截（带 contextFiles 的是代码问答，应走大模型）
      if (requestMode === "build"
        && (!contextFiles || contextFiles.length === 0)
        && fileReferencesIn(trimmed).length === 0) {
        try {
          const hit = await tauriQaLookup(trimmed);
          if (hit) {
            setMessages((prev) => [...prev, {
              role: "assistant",
              content: hit.answer,
              id: `qa-${++msgId.current}`,
            }]);
            markIdle();
            return;
          }
          // 未命中：异步记录到 pending（不阻塞发送流程）
          void tauriQaRecordPending(trimmed).catch(() => {});
        } catch {
          // 问答库查询失败不阻断主流程，照常走大模型
        }
      }

      let planWorkspaceFingerprint: string | undefined;
      if (requestMode === "plan") {
        try {
          planWorkspaceFingerprint = await tauriWorkspaceFingerprint();
          setPlanArtifact(null);
        } catch (e) {
          setMessages((prev) => [
            ...prev,
            { role: "assistant", content: t("chat.plan.snapshotFailed", { error: formatError(e) }), id: `e-${++msgId.current}` },
          ]);
          markIdle();
          return;
        }
      }

      lastRequestRef.current = {
        text,
        contextFiles: contextFiles ? [...contextFiles] : undefined,
      };
      setTurnStatus("running");
      streamingRef.current = true;
      cancelPendingFlush();
      setCurrentAssistant("");
      assistantTextRef.current = "";
      setReasoning("");
      setToolAnnotations([]);
      setTurnSummary(null);
      startTimer();

      const annotations: ToolAnnotation[] = [];

      try {
        const unlisten = await onChatEvent((event: ChatEvent) => {
          switch (event.event_type) {
            case "text":
              assistantTextRef.current += event.data;
              pendingTextRef.current = assistantTextRef.current;
              scheduleFlush();
              break;
            case "reasoning":
              // 同 text：先累积进 ref，rAF 合帧统一 setState，避免高频思考输出每 chunk 重渲
              pendingReasoningRef.current += event.data;
              scheduleFlush();
              break;
            case "tool_call": {
              try {
                const toolData = JSON.parse(event.data) as { id?: string; name?: string };
                const id = toolData.id || `legacy-call-${annotations.length + 1}`;
                annotations.push({
                  id,
                  label: toolData.name || t("chat.streaming.toolCall"),
                  type: "call",
                  startedAt: Date.now(),
                });
                setToolAnnotations([...annotations]);
              } catch (e) {
                // 后端异常数据不应中断整个流式会话，但至少要留下日志。
                console.warn("[useChat] bad tool_call payload:", event.data, e);
              }
              break;
            }
            case "tool_result": {
              try {
                const toolData = JSON.parse(event.data) as {
                  id?: string;
                  name?: string;
                  success?: boolean;
                  summary?: string;
                };
                let matchingIndex = toolData.id
                  ? annotations.findIndex((annotation) => annotation.id === toolData.id)
                  : -1;
                // 兼容没有 Array.findLastIndex 的 Desktop JS 运行目标。
                if (!toolData.id) {
                  for (let index = annotations.length - 1; index >= 0; index -= 1) {
                    const annotation = annotations[index];
                    if (annotation?.type === "call" && annotation.label === toolData.name) {
                      matchingIndex = index;
                      break;
                    }
                  }
                }
                const startedAt = matchingIndex >= 0 ? annotations[matchingIndex]?.startedAt : undefined;
                const completed: ToolAnnotation = {
                  id: toolData.id || annotations[matchingIndex]?.id || `legacy-result-${annotations.length + 1}`,
                  label: toolData.name || annotations[matchingIndex]?.label || t("chat.streaming.toolResult"),
                  type: "result",
                  success: toolData.success,
                  startedAt,
                  durationMs: startedAt === undefined ? undefined : Math.max(0, Date.now() - startedAt),
                  summary: toolData.summary,
                };
                if (matchingIndex >= 0) {
                  annotations[matchingIndex] = completed;
                } else {
                  annotations.push(completed);
                }
                setToolAnnotations([...annotations]);
              } catch (e) {
                // 后端异常数据不应中断整个流式会话，但至少要留下日志。
                console.warn("[useChat] bad tool_result payload:", event.data, e);
              }
              break;
            }
            case "turn_summary": {
              try {
                setTurnSummary(JSON.parse(event.data) as TurnSummary);
              } catch (e) {
                console.warn("[useChat] bad turn_summary payload:", event.data, e);
              }
              break;
            }
            case "done":
              if (requestMode === "plan" && planWorkspaceFingerprint && assistantTextRef.current.trim()) {
                setPlanArtifact({
                  content: assistantTextRef.current,
                  workspaceFingerprint: planWorkspaceFingerprint,
                  createdAt: Date.now(),
                  status: "ready",
                });
              } else if (options?.expectedWorkspaceFingerprint) {
                setPlanArtifact((current) => current ? { ...current, status: "applied" } : current);
              }
              cleanupStream("completed", () => assistantTextRef.current || null);
              break;
            case "error":
              if (options?.expectedWorkspaceFingerprint) {
                setPlanArtifact((current) => current ? { ...current, status: "ready" } : current);
              }
              failRunningTools(event.data);
              setMessages((prev) => [
                ...prev,
                { role: "assistant", content: t("chat.errorPrefix", { error: event.data }), id: `e-${++msgId.current}` },
              ]);
              cleanupStream("failed");
              break;
          }
        });
        unlistenRef.current = unlisten;

        await tauriChatSend(fullMessage, requestMode, options?.expectedWorkspaceFingerprint);
      } catch (e) {
        const error = formatError(e);
        if (options?.expectedWorkspaceFingerprint) {
          setPlanArtifact((current) => current ? {
            ...current,
            status: error.includes("计划上下文已过期") ? "stale" : "ready",
          } : current);
        }
        failRunningTools(error);
        setMessages((prev) => [
          ...prev,
          { role: "assistant", content: t("chat.errorPrefix", { error }), id: `e-${++msgId.current}` },
        ]);
        cleanupStream("failed");
      }
    },
    [mode, startTimer, cleanupStream, scheduleFlush, cancelPendingFlush, failRunningTools, markIdle, t, i18n.language]
  );

  useEffect(() => {
    sendRef.current = send;
  }, [send]);

  useEffect(() => {
    if (streaming || sendingRef.current) return;
    const queue = pendingQueueRef.current;
    if (queue.length === 0) return;
    const next = queue[0];
    if (!next) return;
    const rest = queue.slice(1);
    pendingQueueRef.current = rest;
    setPendingQueue(rest);
    void sendRef.current(next);
  }, [streaming, idleVersion]);

  const removeFromQueue = useCallback((index: number) => {
    setPendingQueue((prev) => {
      const next = prev.filter((_, itemIndex) => itemIndex !== index);
      pendingQueueRef.current = next;
      return next;
    });
  }, []);

  const retryLastTurn = useCallback(() => {
    const request = lastRequestRef.current;
    if (turnStatus !== "failed" || !request || streamingRef.current || sendingRef.current) return;
    void sendRef.current(request.text, request.contextFiles);
  }, [turnStatus]);

  // stop：从 assistantTextRef 读取最新流式文本（不依赖 currentAssistant 闭包）。
  const stop = useCallback(async () => {
    await tauriChatCancel().catch(() => {});
    const partial = assistantTextRef.current;
    setToolAnnotations((current) => current.filter((annotation) => annotation.type === "result"));
    setPlanArtifact((current) => current?.status === "applying" ? { ...current, status: "ready" } : current);
    cleanupStream("cancelled", () => (partial.trim() ? `${partial}\n\n${t("chat.cancelled")}` : null));
  }, [cleanupStream, t]);

  const applyPlan = useCallback(async () => {
    if (!planArtifact || planArtifact.status === "applying" || streamingRef.current || sendingRef.current) return;
    try {
      const currentFingerprint = await tauriWorkspaceFingerprint();
      if (currentFingerprint !== planArtifact.workspaceFingerprint) {
        setPlanArtifact((current) => current ? { ...current, status: "stale" } : current);
        return;
      }
    } catch {
      setPlanArtifact((current) => current ? { ...current, status: "stale" } : current);
      return;
    }

    setPlanArtifact((current) => current ? { ...current, status: "applying" } : current);
    onModeChange?.("build");
    await send(
      `${t("chat.plan.applyPrompt")}\n\n${planArtifact.content}`,
      undefined,
      { mode: "build", expectedWorkspaceFingerprint: planArtifact.workspaceFingerprint },
    );
  }, [onModeChange, planArtifact, send, t]);

  return {
    messages,
    turnStatus,
    streaming,
    currentAssistant,
    reasoning,
    toolAnnotations,
    turnSummary,
    planArtifact,
    elapsed,
    formatElapsed,
    pendingQueue,
    removeFromQueue,
    retryLastTurn,
    applyPlan,
    send,
    stop,
  };
}
