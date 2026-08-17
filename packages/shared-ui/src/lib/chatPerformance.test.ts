import { afterEach, describe, expect, it } from "vitest";
import { createChatPerformanceTracker } from "./chatPerformance";
import { clearPerformanceMetrics, readPerformanceMetrics } from "./performanceMetrics";

afterEach(clearPerformanceMetrics);

describe("chatPerformance", () => {
  it("records the first token once per request", () => {
    const tracker = createChatPerformanceTracker("webui");
    tracker.start(100);
    expect(tracker.recordFirstToken(160)?.value).toBe(60);
    expect(tracker.recordFirstToken(180)).toBeNull();

    tracker.start(200);
    expect(tracker.recordFirstToken(250)?.value).toBe(50);
    expect(readPerformanceMetrics()).toHaveLength(2);
  });

  it("attaches surface details to tool durations", () => {
    const tracker = createChatPerformanceTracker("desktop");
    expect(tracker.recordToolDuration(25, { tool: "read_file" })).toMatchObject({
      name: "chat.tool_duration_ms",
      detail: { surface: "desktop", tool: "read_file" },
    });
  });
});
