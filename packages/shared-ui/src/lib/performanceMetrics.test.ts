import { afterEach, describe, expect, it } from "vitest";
import { createChatPerformanceTracker } from "./chatPerformance";
import {
  clearPerformanceMetrics,
  readPerformanceMetrics,
  recordPerformanceMetric,
  summarizePerformanceMetrics,
} from "./performanceMetrics";

afterEach(clearPerformanceMetrics);

describe("performance metrics", () => {
  it("rejects invalid values and keeps a bounded history", () => {
    expect(recordPerformanceMetric("invalid", -1)).toBeNull();
    for (let index = 0; index < 105; index += 1) recordPerformanceMetric("sample", index);
    expect(readPerformanceMetrics()).toHaveLength(100);
    expect(readPerformanceMetrics()[0]?.value).toBe(5);
  });

  it("summarizes grouped latency distributions", () => {
    const metrics = [
      recordPerformanceMetric("first-token", 100),
      recordPerformanceMetric("ready", 20, undefined, "count"),
      recordPerformanceMetric("first-token", 200),
    ].filter((metric) => metric !== null);

    expect(summarizePerformanceMetrics(metrics)).toEqual([
      { name: "first-token", unit: "milliseconds", latest: 200, average: 150, p50: 100, p95: 200, count: 2 },
      { name: "ready", unit: "count", latest: 20, average: 20, p50: 20, p95: 20, count: 1 },
    ]);
  });

  it("records first-token latency once and enriches tool timings", () => {
    const tracker = createChatPerformanceTracker("desktop");
    expect(tracker.recordFirstToken(100)).toBeNull();
    tracker.start(100);
    expect(tracker.recordFirstToken(160)?.value).toBe(60);
    expect(tracker.recordFirstToken(180)).toBeNull();
    expect(tracker.recordToolDuration(25, { tool: "read_file" })).toMatchObject({
      detail: { surface: "desktop", tool: "read_file" },
    });
  });
});
