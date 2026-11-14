import type { ChatStreamEvent } from "./chat";
import {
  DAEMON_CONNECTION_MODES,
  drainDaemonSseFrames,
  isDaemonConnectionMode,
  parseDaemonSseChunk,
  parseDaemonWireEvent,
  type DaemonSessionSummary,
} from "./daemon";

describe("daemon connection mode", () => {
  it("exposes the two RFC modes", () => {
    expect(DAEMON_CONNECTION_MODES).toEqual(["in_process", "shared"]);
  });

  it("narrow unknown values", () => {
    expect(isDaemonConnectionMode("shared")).toBe(true);
    expect(isDaemonConnectionMode("in_process")).toBe(true);
    expect(isDaemonConnectionMode("always")).toBe(false);
    expect(isDaemonConnectionMode(42)).toBe(false);
  });
});

describe("parseDaemonWireEvent", () => {
  it("maps raw-payload events verbatim", () => {
    expect(parseDaemonWireEvent("text", "你好")).toEqual({
      type: "text",
      data: "你好",
    });
    expect(parseDaemonWireEvent("reasoning", "…")).toEqual({
      type: "reasoning",
      data: "…",
    });
    expect(parseDaemonWireEvent("error", "boom")).toEqual({
      type: "error",
      data: "boom",
    });
  });

  it("maps done regardless of empty data", () => {
    expect(parseDaemonWireEvent("done", "")).toEqual({ type: "done" });
  });

  it("parses JSON payloads and drops malformed ones", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(
      parseDaemonWireEvent(
        "tool_call",
        JSON.stringify({ id: "t1", name: "read_file", arguments: "{}" }),
      ),
    ).toEqual({
      type: "tool_call",
      data: { id: "t1", name: "read_file", arguments: "{}" },
    });
    // 坏 JSON 与形状缺失（缺 arguments）都按坏负载丢弃（严格形状校验）。
    expect(parseDaemonWireEvent("tool_call", "{broken")).toBeNull();
    expect(
      parseDaemonWireEvent("tool_call", JSON.stringify({ id: "t1", name: "read_file" })),
    ).toBeNull();
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });

  it("maps failover and routed", () => {
    expect(
      parseDaemonWireEvent(
        "failover",
        JSON.stringify({ from: "a", to: "b", reason: "rate_limited" }),
      ),
    ).toEqual({
      type: "failover",
      data: { from: "a", to: "b", reason: "rate_limited" },
    });
    expect(
      parseDaemonWireEvent(
        "routed",
        JSON.stringify({ to: "m", tier: "hard", gate: true }),
      ),
    ).toEqual({
      type: "routed",
      data: { to: "m", tier: "hard", gate: true },
    });
  });

  it("maps phase (coordinator plan/execute marker)", () => {
    expect(parseDaemonWireEvent("phase", JSON.stringify({ phase: "execute" }))).toEqual({
      type: "phase",
      data: { phase: "execute" },
    });
  });

  it("returns null for unknown and empty event names", () => {
    expect(parseDaemonWireEvent("unknown", "x")).toBeNull();
    expect(parseDaemonWireEvent("", "x")).toBeNull();
  });
});

describe("drainDaemonSseFrames", () => {
  it("parses axum 0.8 LF-only frames (real wire format)", () => {
    const wire = "event: text\ndata: hi\n\n:\n\nevent: done\ndata: \n\n";
    const { frames, rest } = drainDaemonSseFrames(wire);
    expect(frames).toEqual([
      { event: "text", data: "hi" },
      { event: "done", data: "" },
    ]);
    expect(rest).toBe("");
  });

  it("keeps partial frames in rest and completes them later", () => {
    const first = drainDaemonSseFrames("event: text\ndata: he");
    expect(first.frames).toEqual([]);
    expect(first.rest).toBe("event: text\ndata: he");

    const second = drainDaemonSseFrames(first.rest + "llo\n\n");
    expect(second.frames).toEqual([{ event: "text", data: "hello" }]);
    expect(second.rest).toBe("");
  });

  it("supports CRLF terminators without mis-splitting", () => {
    const { frames, rest } = drainDaemonSseFrames(
      "event: text\r\ndata: hi\r\n\r\nevent: done\r\ndata: \r\n\r\n",
    );
    expect(frames).toEqual([
      { event: "text", data: "hi" },
      { event: "done", data: "" },
    ]);
    expect(rest).toBe("");
  });

  it("joins multi-line data and strips one leading space", () => {
    const { frames } = drainDaemonSseFrames(
      "event: text\ndata: line1\ndata:  indented\n\n",
    );
    expect(frames).toEqual([{ event: "text", data: "line1\n indented" }]);
  });
});

describe("parseDaemonSseChunk", () => {
  it("composes framing and wire mapping into canonical events", () => {
    const { events, rest } = parseDaemonSseChunk(
      'event: tool_call\ndata: {"id":"t1","name":"Bash","arguments":"{\\"command\\":\\"ls\\"}"}\n\nevent: done\ndata: \n\n',
    );
    expect(rest).toBe("");
    expect(events).toHaveLength(2);
    expect(events[0]).toEqual({
      type: "tool_call",
      data: { id: "t1", name: "Bash", arguments: '{"command":"ls"}' },
    });
    expect(events[1]).toEqual({ type: "done" });
  });

  it("skips keep-alive comments in the composed path", () => {
    const { events } = parseDaemonSseChunk(":\n\nevent: done\n\n");
    expect(events).toEqual([{ type: "done" }]);
  });

  it("never emits null members (bad payloads dropped)", () => {
    const { events } = parseDaemonSseChunk(
      'event: tool_result\ndata: {broken\n\nevent: done\n\n',
    );
    expect(events).toEqual([{ type: "done" }]);
  });
});

describe("session summary contract", () => {
  it("accepts the shared/in_process common shape", () => {
    const row: DaemonSessionSummary = {
      id: "abc",
      task_summary: "标题",
      status: "saved",
      model: "glm-5",
      updated_at: "2026-10-26 10:00:00",
      message_count: 3,
      turn_count: 1,
      recovery_point: "最近一条用户消息",
    };
    expect(row.id).toBe("abc");
  });
});

describe("canonical union compatibility", () => {
  it("new members are assignable to ChatStreamEvent", () => {
    const events: ChatStreamEvent[] = [
      { type: "failover", data: { from: "a", to: "b", reason: "x" } },
      { type: "routed", data: { to: "m", tier: "hard", gate: false } },
    ];
    expect(events).toHaveLength(2);
  });
});
