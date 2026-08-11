import { describe, expect, it } from "vitest";
import { reduceChatEvent } from "./chatEvents";

const labels = { toolCall: "Tool call", toolResult: "Tool result" };

describe("reduceChatEvent", () => {
  it("matches tool results by id and preserves timing", () => {
    const started = reduceChatEvent(
      { event_type: "tool_call", data: JSON.stringify({ id: "call-1", name: "read_file" }) },
      [], labels, 100,
    );
    expect(started).toEqual({
      type: "annotations",
      annotations: [{ id: "call-1", label: "read_file", type: "call", startedAt: 100 }],
    });
    if (started.type !== "annotations") throw new Error("expected annotations");

    expect(reduceChatEvent(
      { event_type: "tool_result", data: JSON.stringify({ id: "call-1", name: "read_file", success: true }) },
      started.annotations, labels, 145,
    )).toEqual({
      type: "annotations",
      annotations: [{
        id: "call-1", label: "read_file", type: "result", success: true,
        startedAt: 100, durationMs: 45, summary: undefined,
      }],
    });
  });

  it("matches legacy results to the latest call with the same name", () => {
    const annotations = [
      { id: "first", label: "bash", type: "call" as const, startedAt: 10 },
      { id: "second", label: "bash", type: "call" as const, startedAt: 20 },
    ];
    const result = reduceChatEvent(
      { event_type: "tool_result", data: JSON.stringify({ name: "bash", success: false, summary: "exit 1" }) },
      annotations, labels, 30,
    );
    expect(result.type).toBe("annotations");
    if (result.type !== "annotations") return;
    expect(result.annotations[0]?.type).toBe("call");
    expect(result.annotations[1]).toMatchObject({ id: "second", type: "result", durationMs: 10, summary: "exit 1" });
  });

  it("normalizes summaries and isolates malformed payloads", () => {
    expect(reduceChatEvent(
      { event_type: "turn_summary", data: JSON.stringify({ elapsed_ms: 12, prompt_tokens: 3 }) },
      [], labels,
    )).toMatchObject({ type: "turn_summary", summary: { elapsed_ms: 12, prompt_tokens: 3 } });
    expect(reduceChatEvent(
      { event_type: "tool_call", data: "{" }, [], labels,
    )).toMatchObject({ type: "invalid", eventType: "tool_call", data: "{" });
    expect(reduceChatEvent(
      { event_type: "failover", data: "backup" }, [], labels,
    )).toEqual({ type: "ignored" });
  });
});
