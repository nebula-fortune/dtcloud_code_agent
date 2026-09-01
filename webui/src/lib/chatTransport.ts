import type { ChatTransport } from "@dtcloud/shared-ui/types/chat";
import {
  cancelChat,
  clearChat,
  fetchHistory,
  fetchPendingTurn,
  resumeTurn,
  streamChat,
} from "./api";

/**
 * webui 的 SSE 传输适配器：封装 lib/api 的 REST + SSE 实现为 ChatTransport。
 * parseSseEvent 产出的 StreamEvent 是 canonical ChatStreamEvent 的子类型，
 * 可直接透传，无需转换。
 */
export function createSseChatTransport(): ChatTransport {
  return {
    loadHistory: (sessionId) => fetchHistory(sessionId),
    send: (message, { sessionId, signal }) => {
      if (!sessionId) throw new Error("chatTransport: missing sessionId");
      return streamChat(sessionId, message, signal);
    },
    cancel: (sessionId) => (sessionId ? cancelChat(sessionId) : Promise.resolve()),
    clear: (sessionId) => (sessionId ? clearChat(sessionId) : Promise.resolve()),
    loadPendingTurn: (sessionId) => (sessionId ? fetchPendingTurn(sessionId) : Promise.resolve(null)),
    resumeTurn: (sessionId) => (sessionId ? resumeTurn(sessionId) : Promise.resolve(false)),
  };
}
