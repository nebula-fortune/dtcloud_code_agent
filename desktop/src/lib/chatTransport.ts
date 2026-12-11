import type {
  ChatStreamEvent,
  ChatTransport,
} from "@dtcloud/shared-ui/types/chat";
import type { TurnSummary } from "@dtcloud/shared-ui/types/turn";
import type { AppMode, ChatEvent } from "../types";
import {
  onChatEvent,
  tauriChatCancel,
  tauriChatHistory,
  tauriChatPendingTurn,
  tauriChatRegenerate,
  tauriChatResumeTurn,
  tauriChatSend,
} from "./tauri";

/** desktop 端特有元数据：对话模式与 plan 应用时的工作区基线指纹。 */
export interface DesktopChatMeta {
  contextFiles?: string[];
  mode?: AppMode;
  expectedWorkspaceFingerprint?: string;
}

/**
 * Tauri chat-event 原始事件 {event_type, data: string} → canonical 流事件。
 * 坏负载告警后丢弃（与原 reduceChatEvent 的 invalid 分支一致）；
 * failover / routed / phase 为协议已知、面板暂不消费的事件，透传 canonical
 * 由 useChatCore 的显式 no-op 分支承接。
 */
export function toCanonicalEvent(event: ChatEvent): ChatStreamEvent | null {
  switch (event.event_type) {
    case "text":
    case "reasoning":
    case "error":
      return { type: event.event_type, data: event.data };
    case "done":
      return { type: "done" };
    case "turn_summary":
    case "tool_call":
    case "tool_result":
    case "failover":
    case "routed":
    case "phase": {
      try {
        if (event.event_type === "turn_summary") {
          return { type: "turn_summary", data: JSON.parse(event.data) as TurnSummary };
        }
        return { type: event.event_type, data: JSON.parse(event.data) } as ChatStreamEvent;
      } catch (error) {
        console.warn(`[chatTransport] bad ${event.event_type} payload:`, event.data, error);
        return null;
      }
    }
    default:
      console.warn("[chatTransport] unknown chat-event type:", event.event_type);
      return null;
  }
}

/**
 * desktop 的 Tauri 传输适配器。Tauri 是全局事件推送模型（chat_send 立即返回，
 * 事件经 chat-event 通道到达），这里桥接为 useChatCore 消费的 async iterable：
 * 事件进内部队列，generator 逐个产出，done/error 或本地 abort 时结束并注销监听。
 */
export function createTauriChatTransport(
  getDefaultMode: () => AppMode,
): ChatTransport<DesktopChatMeta> {
  /** send / regenerate 共用：注册事件桥 → 触发 invoke → 逐事件产出。 */
  async function* runTurn(
    invokeTurn: () => Promise<void>,
    signal: AbortSignal,
  ): AsyncGenerator<ChatStreamEvent> {
    const queue: Array<ChatStreamEvent | null> = [];
    let notify: (() => void) | null = null;
    const push = (event: ChatStreamEvent | null) => {
      queue.push(event);
      notify?.();
    };
    const onAbort = () => push(null);
    signal.addEventListener("abort", onAbort);
    let unlisten: (() => void) | null = null;
    try {
      unlisten = await onChatEvent((raw) => {
        const event = toCanonicalEvent(raw);
        if (event) push(event);
      });
      // invoke 失败（含运行时缺失）直接抛出，由 core 的 catch 走异常路径。
      await invokeTurn();
      while (true) {
        if (queue.length === 0) {
          await new Promise<void>((resolve) => {
            notify = resolve;
          });
          notify = null;
        }
        const event = queue.shift() ?? null;
        if (event === null) return;
        yield event;
        if (event.type === "done" || event.type === "error") return;
      }
    } finally {
      signal.removeEventListener("abort", onAbort);
      unlisten?.();
    }
  }

  return {
    // 历史回放：useChatCore 在 sessionId 变化时调用，据此把切过去的会话显示出来。
    loadHistory: async (sessionId) => {
      const rows = await tauriChatHistory(sessionId);
      return rows.map((row) => ({ role: row.role, content: row.content, id: row.id, seq: row.seq }));
    },
    send: (message, { meta, signal }) =>
      runTurn(
        () =>
          tauriChatSend(
            message,
            meta?.mode ?? getDefaultMode(),
            meta?.expectedWorkspaceFingerprint,
          ),
        signal,
      ),
    regenerate: ({ meta, signal }) =>
      runTurn(() => tauriChatRegenerate(meta?.mode ?? getDefaultMode()), signal),
    cancel: () => tauriChatCancel(),
    // 恢复提示：desktop 后端按 AppState 的隐式会话 id 查询/注入。
    loadPendingTurn: () => tauriChatPendingTurn(),
    resumeTurn: () => tauriChatResumeTurn(),
  };
}
