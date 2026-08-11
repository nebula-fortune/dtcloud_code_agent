import { afterEach, describe, expect, it } from "vitest";
import {
  clearPerformanceMetrics,
  readPerformanceMetrics,
  recordPerformanceMetric,
} from "@dtcloud/shared-ui/lib/performanceMetrics";

afterEach(clearPerformanceMetrics);

describe("performanceMetrics", () => {
  it("records valid measurements and rejects invalid values", () => {
    expect(recordPerformanceMetric("app.ready_ms", 42, { theme: "dark" })).toMatchObject({
      name: "app.ready_ms",
      value: 42,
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
});
