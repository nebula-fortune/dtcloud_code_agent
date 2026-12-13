import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useChatCore } from "@dtcloud/shared-ui/hooks/useChatCore";
import { formatSlashCommandHelp } from "@dtcloud/shared-ui/lib/slashCommands";
import { fileReferencesIn } from "@dtcloud/shared-ui/lib/fileReferences";
import {
  tauriActiveSessionId,
  tauriSessionNew,
  tauriSessionOpen,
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
import { createTauriChatTransport, type DesktopChatMeta } from "../lib/chatTransport";
import type { AppMode, PlanArtifact } from "../types";

interface SendOptions {
  mode?: AppMode;
  expectedWorkspaceFingerprint?: string;
}

/**
 * desktop 聊天薄壳：公共状态机在 @dtcloud/shared-ui 的 useChatCore，
 * 这里保留端特有逻辑——斜杠命令族、本地问答库拦截、plan 模式工作区基线
 * 与 planArtifact 生命周期、contextFiles 拼接。
 */
/**
 * 单槽：**一个会话**的完整聊天状态。
 *
 * 「同时看两路」的基底：每个槽是一个独立的 `useChatCore` 实例，各自绑定自己的
 * sessionId、取消令牌与流式状态，因此可以并行跑、互不干扰。
 *
 * `sessionId` 由外层传入——槽不再自己持有会话 id，否则切会话就只能替换同一个实例
 * 的 id，无法让两个实例并存。
 */
function useChatSlot(
  sessionId: string | undefined,
  mode: AppMode = "build",
  onModeChange?: (mode: AppMode) => void,
) {
  const { t, i18n } = useTranslation();
  const [planArtifact, setPlanArtifact] = useState<PlanArtifact | null>(null);
  // modeRef 给 transport 兜底（队列排空重发时取当前 mode），并避免 transport 重建。
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const transport = useMemo(() => createTauriChatTransport(() => modeRef.current), []);
  // plan 模式工作区基线：prepareMessage 阶段快照，done 时写入 planArtifact。
  // 单飞派发（dispatching 守卫）保证它始终对应当前 turn。
  const planFingerprintRef = useRef<string | undefined>(undefined);

  // 会话 id 由外层槽位传入（见 useChatSlot 注释）。这里不再自持 state：
  // 自持会让切会话只能替换同一实例的 id，两个实例无法并存。

  const core = useChatCore<DesktopChatMeta>({
    transport,
    sessionId,
    perfScope: "desktop",
    text: {
      // 后端结构化错误带 `[code] ` 前缀（如 plan_stale），展示层剥离，
      // 机器可读的码只留给 onTurnFailed 的状态判定。
      formatErrorMessage: (error) =>
        t("chat.errorPrefix", { error: error.replace(/^\[[a-z_]+\]\s*/i, "") }),
      describeError: (error) => formatError(error, t("error.operationFailed")),
      cancelledSuffix: () => `\n\n${t("chat.cancelled")}`,
      toolCallLabel: () => t("chat.streaming.toolCall"),
      toolResultLabel: () => t("chat.streaming.toolResult"),
      toolResultSummary: (data) => data.summary,
    },
    behavior: {
      settleToolsOnDone: false,
      dropRunningToolsOnStop: true,
      coalesceAnnotations: true,
      drainAfterLocalCommands: true,
      cancelOnUnmount: false,
      captureUnflushedTextOnStop: true,
      flushReasoningOnStop: false,
      awaitTurnCompletion: false,
    },
    interceptCommand: async (trimmed, helpers) => {
      // ── 斜杠命令拦截（用 split 精确匹配命令名，避免 /modeling 等被 /model 误伤）──
      const parts = trimmed.split(/\s+/);
      const cmd = parts[0];
      const arg = parts.slice(1).join(" ");

      if (cmd === "/clear") {
        setPlanArtifact(null);
        helpers.resetConversation();
        helpers.appendMessage("assistant", t("chat.cmd.clear.done"), "sys");
        return true;
      }
      if (cmd === "/help") {
        const helpText = `${t("chat.cmd.help.title")}\n\n${formatSlashCommandHelp("desktop", i18n.language)}`;
        helpers.appendMessage("assistant", helpText, "sys");
        return true;
      }
      if (cmd === "/webui") {
        window.open("http://localhost:1420", "_blank");
        helpers.appendMessage("assistant", t("chat.cmd.webui.done"), "sys");
        return true;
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
            helpers.appendMessage(
              "assistant",
              `${t("chat.cmd.model.current", { model: config.defaultModel })}\n\n${t("chat.cmd.model.availableTitle")}\n\n${lines}\n\n${t("chat.cmd.model.usage")}`,
              "sys",
            );
          } catch (e) {
            helpers.appendMessage("assistant", t("chat.cmd.model.fetchFailed", { error: formatError(e, t("error.operationFailed")) }), "sys");
          }
          return true;
        }
        try {
          const result = await tauriSwitchModel(arg);
          helpers.appendMessage("assistant", t("chat.cmd.model.switched", { result }), "sys");
        } catch (e) {
          helpers.appendMessage("assistant", formatError(e, t("error.operationFailed")), "sys");
        }
        return true;
      }
      if (cmd === "/list-modules") {
        try {
          const modules = await tauriDtcloudListModules();
          const list = modules.map((m) => `- ${m.name} (${m.description || t("chat.cmd.listModules.noDesc")})`).join("\n") || t("chat.cmd.listModules.empty");
          helpers.appendMessage("assistant", `${t("chat.cmd.listModules.title")}\n\n${list}`, "sys");
        } catch (e) {
          helpers.appendMessage("assistant", t("chat.cmd.listModules.fetchFailed", { error: formatError(e, t("error.operationFailed")) }), "sys");
        }
        return true;
      }
      if (cmd === "/create-module") {
        const name = arg;
        if (!name) {
          helpers.appendMessage("assistant", t("chat.cmd.createModule.usage"), "sys");
          return true;
        }
        // 先检查 DTCloud 环境
        try {
          const env = await tauriCheckDtcloudEnvironment();
          if (!env.dtcloud_installed) {
            helpers.appendMessage("assistant", t("chat.cmd.createModule.frameworkMissing"), "sys");
            return true;
          }
        } catch (e) {
          console.warn("[useChat] check dtcloud env failed", e);
        }
        try {
          const result = await tauriDtcloudCreateModule(name);
          helpers.appendMessage("assistant", t("chat.cmd.createModule.created", { result }), "sys");
        } catch (e) {
          helpers.appendMessage("assistant", t("chat.cmd.createModule.createFailed", { error: formatError(e, t("error.operationFailed")) }), "sys");
        }
        return true;
      }
      if (cmd === "/delete-module") {
        const name = arg;
        if (!name) {
          helpers.appendMessage("assistant", t("chat.cmd.deleteModule.usage"), "sys");
          return true;
        }
        try {
          const result = await tauriDtcloudDeleteModule(name);
          helpers.appendMessage("assistant", t("chat.cmd.deleteModule.deleted", { result }), "sys");
        } catch (e) {
          helpers.appendMessage("assistant", t("chat.cmd.deleteModule.deleteFailed", { error: formatError(e, t("error.operationFailed")) }), "sys");
        }
        return true;
      }
      return false;
    },
    prepareMessage: async ({ text, trimmed, meta, helpers }) => {
      const requestMode = meta?.mode ?? modeRef.current;

      let fullMessage = text;
      if (meta?.contextFiles && meta.contextFiles.length > 0) {
        for (const filePath of meta.contextFiles) {
          try {
            const content = await tauriReadFile(filePath);
            fullMessage += `\n\n--- ${pathBasename(filePath)} ---\n${content}`;
          } catch (e) {
            // 上下文文件读取失败：在消息里附提示，让用户知道附带失败
            console.warn("[useChat] read context file failed", filePath, e);
            fullMessage += `\n\n--- ${filePath} ${t("chat.readFileFailed")} ---\n`;
          }
        }
      }

      // ── 本地问答库拦截（不走大模型）──
      // user 气泡已由 core 落库，现在查本地库：
      //   命中 → 直接追加 AI 回复并结束（不进 streaming，零延迟零成本）
      //   未命中 → 记录到 pending 收集，继续走大模型流程
      // 仅当无附带文件时拦截（带 contextFiles 的是代码问答，应走大模型）
      if (requestMode === "build"
        && (!meta?.contextFiles || meta.contextFiles.length === 0)
        && fileReferencesIn(trimmed).length === 0) {
        try {
          const hit = await tauriQaLookup(trimmed);
          if (hit) {
            helpers.appendMessage("assistant", hit.answer, "qa");
            return null;
          }
          // 未命中：异步记录到 pending（不阻塞发送流程）
          void tauriQaRecordPending(trimmed).catch(() => {});
        } catch {
          // 问答库查询失败不阻断主流程，照常走大模型
        }
      }

      if (requestMode === "plan") {
        try {
          planFingerprintRef.current = await tauriWorkspaceFingerprint();
          setPlanArtifact(null);
        } catch (e) {
          helpers.appendMessage("assistant", t("chat.plan.snapshotFailed", { error: formatError(e, t("error.operationFailed")) }), "e");
          return null;
        }
      } else {
        planFingerprintRef.current = undefined;
      }

      return fullMessage;
    },
    onTurnDone: (finalText, meta) => {
      const requestMode = meta?.mode ?? modeRef.current;
      const fingerprint = planFingerprintRef.current;
      if (requestMode === "plan" && fingerprint && finalText.trim()) {
        setPlanArtifact({
          content: finalText,
          workspaceFingerprint: fingerprint,
          createdAt: Date.now(),
          status: "ready",
        });
      } else if (meta?.expectedWorkspaceFingerprint) {
        setPlanArtifact((current) => current ? { ...current, status: "applied" } : current);
      }
    },
    onTurnFailed: (error, meta, source) => {
      if (!meta?.expectedWorkspaceFingerprint) return;
      // 结构化错误码（chat_send 的 `[plan_stale]` 前缀）判定计划过期，
      // 不再匹配报错文案本身——文案改写/本地化不会破坏状态判定。
      setPlanArtifact((current) => current ? {
        ...current,
        status: source === "exception" && error.includes("[plan_stale]") ? "stale" : "ready",
      } : current);
    },
    onStop: () => {
      setPlanArtifact((current) => current?.status === "applying" ? { ...current, status: "ready" } : current);
    },
    // retry 丢弃一次性的 mode/指纹覆盖，回到发送时的默认解析（与改造前一致）。
    retryMeta: (meta) => (meta ? { contextFiles: meta.contextFiles } : undefined),
  });

  const coreStreaming = core.streaming;
  const coreSend = core.send;

  const send = useCallback(
    (text: string, contextFiles?: string[], options?: SendOptions) =>
      coreSend(text, {
        contextFiles,
        mode: options?.mode ?? modeRef.current,
        expectedWorkspaceFingerprint: options?.expectedWorkspaceFingerprint,
      }),
    [coreSend],
  );

  const applyPlan = useCallback(async () => {
    if (!planArtifact || planArtifact.status === "applying" || coreStreaming) return;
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
  }, [onModeChange, planArtifact, coreStreaming, send, t]);

  return {
    sessionId,
    messages: core.messages,
    turnStatus: core.turnStatus,
    streaming: coreStreaming,
    currentAssistant: core.streamingContent,
    reasoning: core.reasoning,
    toolAnnotations: core.toolAnnotations,
    turnSummary: core.turnSummary,
    planArtifact,
    activeTool: core.activeTool,
    elapsed: core.elapsed,
    formatElapsed: core.formatElapsed,
    pendingQueue: core.pendingQueue,
    removeFromQueue: core.removeFromQueue,
    retryLastTurn: core.retryLastTurn,
    regenerateLastTurn: core.regenerateLastTurn,
    canRegenerate: core.canRegenerate,
    pendingTurn: core.pendingTurn,
    resumePendingTurn: core.resumePendingTurn,
    applyPlan,
    send,
    stop: core.stop,
  };
}

/** 单个槽的返回值（供「两路并列」消费）。 */
export type ChatSlot = ReturnType<typeof useChatSlot>;

/**
 * 双槽聊天：主槽 = 当前展示的会话，副槽 = 上一个会话。
 *
 * 槽是**固定的两个位置**，会话在位置之间移动。之所以固定位置而不是按需创建：
 * React 的 hook 数量必须在渲染间保持稳定，「位置固定、id 移动」才能让两路各自
 * 拥有一张独立的状态表（各自的 useChatCore、取消令牌、流式缓冲）。
 *
 * 当前只把主槽铺平返回，UI 行为与改造前完全一致；副槽通过 `secondary` 暴露，
 * 留给「两路并列展示」使用。
 */
export function useChat(mode: AppMode = "build", onModeChange?: (mode: AppMode) => void) {
  const [slots, setSlots] = useState<[string | undefined, string | undefined]>([
    undefined,
    undefined,
  ]);

  // 首屏：读后端当前会话 id 填进主槽（副槽留空，等第一次切换才启用）。
  useEffect(() => {
    let alive = true;
    tauriActiveSessionId()
      .then((id) => {
        if (alive && id) setSlots((prev) => [id, prev[1]]);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const primary = useChatSlot(slots[0], mode, onModeChange);
  const secondary = useChatSlot(slots[1], mode, onModeChange);

  // 切到已有会话：目标进主槽，原主槽降为副槽——原会话的实例因此继续存活，
  // 切回时不必重建（它的缓存、水位都在自己的 core 里）。
  const switchSession = useCallback(async (id: string) => {
    await tauriSessionOpen(id);
    setSlots((prev) => {
      const [current, background] = prev;
      if (current === id) return prev;
      // 目标已在副槽：两边互换，避免把副槽丢掉。
      if (background === id) return [background, current];
      return [id, current];
    });
  }, []);

  const newSession = useCallback(async () => {
    const id = await tauriSessionNew();
    // 新会话进主槽，原主槽降为副槽（不丢它正在跑的状态）。
    setSlots((prev) => [id, prev[0]]);
  }, []);

  return {
    ...primary,
    switchSession,
    newSession,
    /** 副槽 API：供「两路并列展示」使用，当前 UI 未消费。 */
    secondary,
  };
}
