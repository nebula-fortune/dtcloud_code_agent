import { afterEach, describe, expect, it, vi } from "vitest";
import type { StreamEvent } from "../../types";
import { branchSession, fetchHistory, fetchSessions, regenerateChat, streamChat } from "../api";

/** Build a fake fetch Response whose body streams the given SSE chunks. */
function sseResponse(...chunks: string[]): Response {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  });
  return { ok: true, body } as unknown as Response;
}

async function collect(gen: AsyncGenerator<StreamEvent>): Promise<StreamEvent[]> {
  const events: StreamEvent[] = [];
  for await (const ev of gen) events.push(ev);
  return events;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("streamChat SSE parsing", () => {
  it("joins multiple data: lines of one event with newlines", async () => {
    // axum's Event::data() splits text containing "\n" into separate
    // data: lines; all of them must be kept, not just the last one.
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(sseResponse("event: text\ndata: first line\ndata: second line\n\n"))
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([{ type: "text", data: "first line\nsecond line" }]);
  });

  it("preserves indentation and blank lines in data", async () => {
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValue(
          sseResponse("event: text\ndata: def f():\ndata:     return 1\ndata:\ndata: done\n\n")
        )
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([{ type: "text", data: "def f():\n    return 1\n\ndone" }]);
  });

  it("strips only the single leading space after data:", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(sseResponse("event: text\ndata:  two spaces kept\n\n"))
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([{ type: "text", data: " two spaces kept" }]);
  });

  it("reassembles lines split across chunks", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(sseResponse("event: text\nda", "ta: hello", "\ndata: world\n\n"))
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([{ type: "text", data: "hello\nworld" }]);
  });

  it("reassembles a blank-line delimiter split across chunks", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(sseResponse("event: text\ndata: one\n", "\nevent: text\ndata: two\n\n"))
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([
      { type: "text", data: "one" },
      { type: "text", data: "two" },
    ]);
  });

  it("dispatches every frame when one chunk holds many events", async () => {
    const frames = Array.from({ length: 50 }, (_, i) => `event: text\ndata: ${i}\n\n`);
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(sseResponse(...frames)));
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toHaveLength(50);
    expect(events[49]).toEqual({ type: "text", data: "49" });
  });

  it("keeps event dispatch for tool_call, done, and error unchanged", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        sseResponse(
          'event: tool_call\ndata: {"name":"read_file"}\n\n',
          "event: done\ndata: {}\n\n",
          "event: error\ndata: boom\n\n"
        )
      )
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([
      { type: "tool_call", data: { name: "read_file" } },
      { type: "done" },
      { type: "error", data: "boom" },
    ]);
  });

  it("skips a malformed tool_call payload without aborting the stream", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        sseResponse(
          "event: tool_call\ndata: {not json\n\n",
          "event: text\ndata: still alive\n\n"
        )
      )
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([{ type: "text", data: "still alive" }]);
    expect(warn).toHaveBeenCalledOnce();
    warn.mockRestore();
  });

  it("skips a malformed tool_result payload without aborting the stream", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        sseResponse("event: tool_result\ndata: [broken\n\n", "event: done\ndata: {}\n\n")
      )
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([{ type: "done" }]);
    expect(warn).toHaveBeenCalledOnce();
    warn.mockRestore();
  });

  it("flushes a trailing event that has no blank-line terminator", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        sseResponse("event: text\ndata: first\n\n", "event: text\ndata: trailing")
      )
    );
    const events = await collect(streamChat("s1", "hi"));
    expect(events).toEqual([
      { type: "text", data: "first" },
      { type: "text", data: "trailing" },
    ]);
  });

  it("throws a meaningful error when the response has no body", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({ ok: true, body: null } as unknown as Response)
    );
    await expect(collect(streamChat("s1", "hi"))).rejects.toThrow(
      "chat/stream: response has no body"
    );
  });
});

describe("regenerateChat", () => {
  it("posts to /api/chat/regenerate with the session header and parses the SSE stream", async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      sseResponse("event: text\ndata: fresh\n\n", "event: done\ndata: {}\n\n")
    );
    vi.stubGlobal("fetch", fetchMock);

    const events = await collect(regenerateChat("s1"));

    expect(fetchMock).toHaveBeenCalledWith(
      "/api/chat/regenerate",
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ "X-Session-Id": "s1" }),
        body: "{}",
      })
    );
    expect(events).toEqual([{ type: "text", data: "fresh" }, { type: "done" }]);
  });
});

describe("fetchSessions", () => {
  it("maps the structured session contract", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        sessions: [{
          id: "s1",
          task_summary: "修复登录",
          status: "running",
          model: "gpt-5.6-sol",
          updated_at: "2026-08-09 12:00:00",
          message_count: 8,
          turn_count: 2,
          recovery_point: "继续运行测试",
        }],
      }),
    }));

    await expect(fetchSessions()).resolves.toEqual([{
      id: "s1",
      taskSummary: "修复登录",
      status: "running",
      model: "gpt-5.6-sol",
      updatedAt: "2026-08-09 12:00:00",
      messageCount: 8,
      turnCount: 2,
      recoveryPoint: "继续运行测试",
    }]);
  });
});

describe("session branching", () => {
  it("preserves stable history sequence metadata", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        messages: [{ seq: 7, role: "assistant", content: "已完成", branchable: true }],
      }),
    }));

    await expect(fetchHistory("source")).resolves.toEqual([{
      id: "h-1",
      seq: 7,
      role: "assistant",
      content: "已完成",
      branchable: true,
    }]);
  });

  it("creates a branch through the selected persisted sequence", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ session_id: "branch-1" }),
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(branchSession("source-1", 7)).resolves.toBe("branch-1");
    expect(fetchMock).toHaveBeenCalledWith("/api/session/branch", expect.objectContaining({
      method: "POST",
      headers: expect.objectContaining({ "X-Session-Id": "source-1" }),
      body: JSON.stringify({ through_seq: 7 }),
    }));
  });
});
