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
  tauriSessionEventsSince,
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
/**
 * 事件是否属于**别的**会话。
 *
 * 后端信封带 `session_id`。单会话时它恒等于当前会话，看不出作用；一旦并行
 * （3b）两轮同时跑，不按会话分流就会把 A 的 token 流水画进 B 的对话里。
 *
 * `session_id` 缺失（老后端 / 共享 daemon 路径）时放行——宁可多渲染，也不
 * 因为字段缺失把整轮事件丢掉。
 */
export function isForeignEvent(raw: ChatEvent, expectedSessionId?: string): boolean {
  if (!expectedSessionId) return false;
  const incoming = raw.session_id;
  if (!incoming) return false;
  return incoming !== expectedSessionId;
}

export function createTauriChatTransport(
  getDefaultMode: () => AppMode,
): ChatTransport<DesktopChatMeta> {
  /** send / regenerate 共用：注册事件桥 → 触发 invoke → 逐事件产出。 */
  async function* runTurn(
    invokeTurn: () => Promise<void>,
    signal: AbortSignal,
    expectedSessionId?: string,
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
        if (isForeignEvent(raw, expectedSessionId)) return;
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
    send: (message, { meta, signal, sessionId }) =>
      runTurn(
        () =>
          tauriChatSend(
            message,
            meta?.mode ?? getDefaultMode(),
            meta?.expectedWorkspaceFingerprint,
            sessionId,
          ),
        signal,
        sessionId,
      ),
    regenerate: ({ meta, signal, sessionId }) =>
      runTurn(() => tauriChatRegenerate(meta?.mode ?? getDefaultMode()), signal, sessionId),
    cancel: (sessionId) => tauriChatCancel(sessionId),
    // 恢复提示：desktop 后端按 AppState 的隐式会话 id 查询/注入。
    loadPendingTurn: () => tauriChatPendingTurn(),
    resumeTurn: () => tauriChatResumeTurn(),
    // 切回仍在后台跑的会话时补缺口：把线上的 {event_type,data} 还原成 canonical。
    loadEventsSince: async (sessionId, afterSeq) => {
      const { head_seq: headSeq, events } = await tauriSessionEventsSince(sessionId, afterSeq);
      const canonical: ChatStreamEvent[] = [];
      for (const row of events) {
        const parsed = toCanonicalEvent({ event_type: row.event_type, data: row.data } as ChatEvent);
        // 坏负载丢弃（与实时路径同一套适配器判定，避免两条路对同一事件解释不同）。
        if (parsed) canonical.push(parsed);
      }
      return { headSeq, events: canonical };
    },
  };
}
