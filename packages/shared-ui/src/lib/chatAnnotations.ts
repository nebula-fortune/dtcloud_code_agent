import type { ToolAnnotation, ToolEventData } from "../types/chat";

export interface ToolReduceOptions {
  /** data.name 缺失时的兜底标签（desktop 旧负载；webui 事件始终带 name）。 */
  toolCallLabel: () => string;
  toolResultLabel: () => string;
  /**
   * result 事件的摘要来源（两端分叉）：
   * webui 在失败时由 result 文本归纳单行原因；desktop 直取 payload.summary。
   */
  toolResultSummary?: (data: ToolEventData) => string | undefined;
}

/** tool_call：追加一条 call 注释。id 缺失时按 legacy-call-N 兜底（旧负载）。 */
export function applyToolCall(
  annotations: readonly ToolAnnotation[],
  data: ToolEventData,
  options: ToolReduceOptions,
  now = Date.now(),
): ToolAnnotation[] {
  return [...annotations, {
    id: data.id || `legacy-call-${annotations.length + 1}`,
    label: data.name || options.toolCallLabel(),
    type: "call",
    startedAt: now,
  }];
}

/**
 * tool_result：按 call id 原位更新；无 id 的旧负载倒序匹配最近一条同名 call。
 * 返回值带上归约出的 completed 注释，供耗时埋点等消费。
 */
export function applyToolResult(
  annotations: readonly ToolAnnotation[],
  data: ToolEventData,
  options: ToolReduceOptions,
  now = Date.now(),
): { annotations: ToolAnnotation[]; completed: ToolAnnotation } {
  const next = [...annotations];
  let matchingIndex = data.id
    ? next.findIndex((annotation) => annotation.id === data.id)
    : -1;
  if (!data.id) {
    for (let index = next.length - 1; index >= 0; index -= 1) {
      const annotation = next[index];
      if (annotation?.type === "call" && annotation.label === data.name) {
        matchingIndex = index;
        break;
      }
    }
  }
  const matching = matchingIndex >= 0 ? next[matchingIndex] : undefined;
  const completed: ToolAnnotation = {
    id: data.id || matching?.id || `legacy-result-${next.length + 1}`,
    label: data.name || matching?.label || options.toolResultLabel(),
    type: "result",
    success: data.success,
    startedAt: matching?.startedAt,
    durationMs: matching?.startedAt === undefined
      ? undefined
      : Math.max(0, now - matching.startedAt),
    summary: options.toolResultSummary?.(data),
  };
  if (matchingIndex >= 0) next[matchingIndex] = completed;
  else next.push(completed);
  return { annotations: next, completed };
}

/** turn 终结时把仍在运行的工具统一标记为失败，避免时间线上残留"永远运行中"。 */
export function settleRunningAnnotations(
  annotations: readonly ToolAnnotation[],
  summary: string,
  now = Date.now(),
): ToolAnnotation[] {
  return annotations.map((annotation) => (
    annotation.type === "result" ? annotation : {
      ...annotation,
      type: "result",
      success: false,
      durationMs: annotation.startedAt === undefined
        ? undefined
        : Math.max(0, now - annotation.startedAt),
      summary,
    }
  ));
}
