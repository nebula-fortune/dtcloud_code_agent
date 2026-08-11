import type { ChatEvent, ToolAnnotation, TurnSummary } from "../types";

interface EventLabels {
  toolCall: string;
  toolResult: string;
}

export type ChatEventTransition =
  | { type: "text" | "reasoning" | "error"; data: string }
  | { type: "annotations"; annotations: ToolAnnotation[] }
  | { type: "turn_summary"; summary: TurnSummary }
  | { type: "done" | "ignored" }
  | { type: "invalid"; eventType: string; data: string; error: unknown };

export function reduceChatEvent(
  event: ChatEvent,
  annotations: readonly ToolAnnotation[],
  labels: EventLabels,
  now = Date.now(),
): ChatEventTransition {
  if (event.event_type === "text" || event.event_type === "reasoning" || event.event_type === "error") {
    return { type: event.event_type, data: event.data };
  }
  if (event.event_type === "done") return { type: "done" };
  if (event.event_type === "turn_summary") {
    try {
      return { type: "turn_summary", summary: JSON.parse(event.data) as TurnSummary };
    } catch (error) {
      return { type: "invalid", eventType: event.event_type, data: event.data, error };
    }
  }
  if (event.event_type !== "tool_call" && event.event_type !== "tool_result") {
    return { type: "ignored" };
  }

  try {
    const payload = JSON.parse(event.data) as {
      id?: string;
      name?: string;
      success?: boolean;
      summary?: string;
    };
    const next = [...annotations];
    if (event.event_type === "tool_call") {
      next.push({
        id: payload.id || `legacy-call-${next.length + 1}`,
        label: payload.name || labels.toolCall,
        type: "call",
        startedAt: now,
      });
      return { type: "annotations", annotations: next };
    }

    let matchingIndex = payload.id
      ? next.findIndex((annotation) => annotation.id === payload.id)
      : -1;
    if (!payload.id) {
      for (let index = next.length - 1; index >= 0; index -= 1) {
        const annotation = next[index];
        if (annotation?.type === "call" && annotation.label === payload.name) {
          matchingIndex = index;
          break;
        }
      }
    }
    const matching = matchingIndex >= 0 ? next[matchingIndex] : undefined;
    const completed: ToolAnnotation = {
      id: payload.id || matching?.id || `legacy-result-${next.length + 1}`,
      label: payload.name || matching?.label || labels.toolResult,
      type: "result",
      success: payload.success,
      startedAt: matching?.startedAt,
      durationMs: matching?.startedAt === undefined ? undefined : Math.max(0, now - matching.startedAt),
      summary: payload.summary,
    };
    if (matchingIndex >= 0) next[matchingIndex] = completed;
    else next.push(completed);
    return { type: "annotations", annotations: next };
  } catch (error) {
    return { type: "invalid", eventType: event.event_type, data: event.data, error };
  }
}
