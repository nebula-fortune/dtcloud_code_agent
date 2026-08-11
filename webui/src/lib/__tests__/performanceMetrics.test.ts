import { afterEach, describe, expect, it } from "vitest";
import {
  clearPerformanceMetrics,
  readPerformanceMetrics,
  recordPerformanceMetric,
  summarizePerformanceMetrics,
} from "@dtcloud/shared-ui/lib/performanceMetrics";

afterEach(clearPerformanceMetrics);

describe("performanceMetrics", () => {
  it("records valid measurements and rejects invalid values", () => {
    expect(recordPerformanceMetric("app.ready_ms", 42, { theme: "dark" })).toMatchObject({
      name: "app.ready_ms",
      value: 42,
      unit: "milliseconds",
      detail: { theme: "dark" },
    });
    expect(recordPerformanceMetric("invalid", -1)).toBeNull();
    expect(readPerformanceMetrics()).toHaveLength(1);
  });

  it("keeps a bounded in-memory history", () => {
    for (let index = 0; index < 105; index += 1) {
      recordPerformanceMetric("sample", index);
    }
    const metrics = readPerformanceMetrics();
    expect(metrics).toHaveLength(100);
    expect(metrics[0]?.value).toBe(5);
  });

  it("summarizes latest and average values by metric name", () => {
    const metrics = [
      recordPerformanceMetric("chat.first_token_ms", 100),
      recordPerformanceMetric("app.ready_ms", 20),
      recordPerformanceMetric("chat.first_token_ms", 200),
    ].filter((metric) => metric !== null);

    expect(summarizePerformanceMetrics(metrics)).toEqual([
      { name: "chat.first_token_ms", unit: "milliseconds", latest: 200, average: 150, p50: 100, p95: 200, count: 2 },
      { name: "app.ready_ms", unit: "milliseconds", latest: 20, average: 20, p50: 20, p95: 20, count: 1 },
    ]);
  });

  it("preserves count metrics without treating them as durations", () => {
    const metric = recordPerformanceMetric("session.reconnect_attempt", 2, undefined, "count");
    expect(metric?.unit).toBe("count");
    expect(summarizePerformanceMetrics(metric ? [metric] : [])[0]).toMatchObject({ unit: "count", latest: 2 });
  });
});
