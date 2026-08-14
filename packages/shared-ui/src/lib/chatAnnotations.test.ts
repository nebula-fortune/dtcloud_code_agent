import { describe, expect, it } from "vitest";
import {
  applyToolCall,
  applyToolResult,
  settleRunningAnnotations,
  type ToolReduceOptions,
} from "./chatAnnotations";
import type { ToolAnnotation } from "../types/chat";

const options: ToolReduceOptions = {
  toolCallLabel: () => "Tool call",
  toolResultLabel: () => "Tool result",
  toolResultSummary: (data) => data.summary,
};

describe("applyToolCall", () => {
  it("appends a call annotation with the current timestamp", () => {
    expect(applyToolCall([], { id: "call-1", name: "read_file" }, options, 100)).toEqual([
      { id: "call-1", label: "read_file", type: "call", startedAt: 100 },
    ]);
  });

  it("falls back to legacy id and label when the payload lacks them", () => {
    const existing: ToolAnnotation[] = [
      { id: "call-0", label: "bash", type: "call", startedAt: 1 },
    ];
    expect(applyToolCall(existing, {}, options, 50)).toEqual([
      existing[0],
      { id: "legacy-call-2", label: "Tool call", type: "call", startedAt: 50 },
    ]);
  });
});

describe("applyToolResult", () => {
  it("matches by call id, updates in place and preserves timing", () => {
    const started = applyToolCall([], { id: "call-1", name: "read_file" }, options, 100);
    const { annotations, completed } = applyToolResult(
      started,
      { id: "call-1", name: "read_file", success: true },
      options,
      145,
    );
    expect(annotations).toEqual([{
      id: "call-1",
      label: "read_file",
      type: "result",
      success: true,
      startedAt: 100,
      durationMs: 45,
      summary: undefined,
    }]);
    expect(completed.durationMs).toBe(45);
  });

  it("matches legacy results to the latest call with the same name", () => {
    const annotations: ToolAnnotation[] = [
      { id: "first", label: "bash", type: "call", startedAt: 10 },
      { id: "second", label: "bash", type: "call", startedAt: 20 },
    ];
    const { annotations: next } = applyToolResult(
      annotations,
      { name: "bash", success: false, summary: "exit 1" },
      options,
      30,
    );
    expect(next[0]?.type).toBe("call");
    expect(next[1]).toMatchObject({
      id: "second",
      type: "result",
      durationMs: 10,
      summary: "exit 1",
    });
  });

  it("pushes a standalone result when no call matches", () => {
    const { annotations } = applyToolResult(
      [],
      { id: "orphan", name: "shell", success: true },
      options,
      10,
    );
    expect(annotations).toEqual([expect.objectContaining({
      id: "orphan",
      type: "result",
      durationMs: undefined,
    })]);
  });

  it("lets the surface decide the result summary source", () => {
    const started = applyToolCall([], { id: "c", name: "shell" }, options, 0);
    const webuiStyle: ToolReduceOptions = {
      ...options,
      toolResultSummary: (data) => (data.success ? undefined : `failed: ${data.result ?? ""}`),
    };
    const { annotations } = applyToolResult(
      started,
      { id: "c", name: "shell", success: false, result: "boom", summary: "raw" },
      webuiStyle,
      5,
    );
    expect(annotations[0]?.summary).toBe("failed: boom");
  });
});

describe("settleRunningAnnotations", () => {
  it("marks running calls as failed and keeps finished results untouched", () => {
    const annotations: ToolAnnotation[] = [
      { id: "done-1", label: "read_file", type: "result", success: true, summary: "ok" },
      { id: "run-1", label: "shell", type: "call", startedAt: 100 },
    ];
    expect(settleRunningAnnotations(annotations, "cancelled", 250)).toEqual([
      annotations[0],
      {
        id: "run-1",
        label: "shell",
        type: "result",
        success: false,
        startedAt: 100,
        durationMs: 150,
        summary: "cancelled",
      },
    ]);
  });
});
