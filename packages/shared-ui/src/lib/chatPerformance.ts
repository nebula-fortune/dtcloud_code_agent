import { recordPerformanceMetric, type PerformanceMetric } from "./performanceMetrics";

export interface ChatPerformanceTracker {
  start: (startedAt?: number) => void;
  recordFirstToken: (receivedAt?: number) => PerformanceMetric | null;
  recordToolDuration: (durationMs: number, detail?: Record<string, string | number | boolean>) => PerformanceMetric | null;
}

export function createChatPerformanceTracker(surface: string): ChatPerformanceTracker {
  let startedAt = 0;
  let firstTokenRecorded = false;

  return {
    start(nextStartedAt = performance.now()) {
      startedAt = nextStartedAt;
      firstTokenRecorded = false;
    },
    recordFirstToken(receivedAt = performance.now()) {
      if (firstTokenRecorded || startedAt <= 0) return null;
      firstTokenRecorded = true;
      return recordPerformanceMetric("chat.first_token_ms", Math.max(0, receivedAt - startedAt), { surface });
    },
    recordToolDuration(durationMs, detail) {
      return recordPerformanceMetric("chat.tool_duration_ms", durationMs, { surface, ...detail });
    },
  };
}
