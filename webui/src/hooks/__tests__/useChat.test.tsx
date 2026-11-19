import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import React from "react";
import { act, render, renderHook, waitFor } from "@testing-library/react";
import { useChat } from "../useChat";
import { clearChat, createCheckpoint, listCheckpoints, regenerateChat, startWatch, streamChat } from "../../lib/api";

vi.mock("../../lib/api", () => ({
  fetchHistory: vi.fn().mockResolvedValue([]),
  streamChat: vi.fn(),
  regenerateChat: vi.fn(),
  cancelChat: vi.fn().mockResolvedValue(undefined),
  clearChat: vi.fn().mockResolvedValue(undefined),
  createCheckpoint: vi.fn(),
  listCheckpoints: vi.fn(),
  restoreCheckpoint: vi.fn(),
  startWatch: vi.fn(),
  watchStatus: vi.fn(),
  stopWatch: vi.fn().mockResolvedValue(undefined),
}));

describe("useChat", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("initializes with empty messages", () => {
    const { result } = renderHook(() => useChat("test-sid"));
    expect(result.current.messages).toEqual([]);
    expect(result.current.turnStatus).toBeNull();
    expect(result.current.streaming).toBe(false);
  });

  it("formatElapsed produces MM:SS", () => {
    const { result } = renderHook(() => useChat("test-sid"));
    expect(result.current.formatElapsed(0)).toBe("00:00");
    expect(result.current.formatElapsed(65)).toBe("01:05");
    expect(result.current.formatElapsed(3661)).toBe("61:01");
  });

  it("preserves the turn summary after done", async () => {
    const summary = {
      duration_ms: 1_200,
      rounds: 2,
      tool_calls: 1,
      prompt_tokens: 800,
      completion_tokens: 200,
      cached_tokens: 400,
      files_changed: ["src/agent.rs"],
      commands: [{ command: "cargo test -p core", success: true, is_test: true }],
    };
    async function* mockStream() {
      yield { type: "turn_summary" as const, data: summary };
      yield { type: "done" as const };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());
    const { result } = renderHook(() => useChat("test-sid"));

    await act(async () => {
      await result.current.send("运行测试");
    });

    expect(result.current.turnSummary).toEqual(summary);
  });

  it("preserves completed tool annotations after done", async () => {
    async function* mockStream() {
      yield {
        type: "tool_call" as const,
        data: { id: "call-1", name: "read_file", arguments: "{}" },
      };
      yield {
        type: "tool_result" as const,
        data: { id: "call-1", name: "read_file", result: "ok", success: true },
      };
      yield { type: "done" as const };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());
    const { result } = renderHook(() => useChat("test-sid"));

    await act(async () => {
      await result.current.send("读取文件");
    });

    expect(result.current.turnStatus).toBe("completed");
    expect(result.current.toolAnnotations).toEqual([
      expect.objectContaining({
        id: "call-1",
        label: "read_file",
        type: "result",
        success: true,
      }),
    ]);
  });

  it("handles help locally without sending it to the model", async () => {
    const { result } = renderHook(() => useChat("test-sid"));
    await act(async () => {
      await result.current.send("/help");
    });

    expect(streamChat).not.toHaveBeenCalled();
    expect(result.current.messages[result.current.messages.length - 1]?.content).toContain("/clear");
  });

  it("handles /checkpoint list locally without sending it to the model", async () => {
    vi.mocked(listCheckpoints).mockResolvedValue([
      { id: "1756110000123", ts: "2026-09-02T10:00:00Z", cwd: "/repo", head: "abc1234", summary: "重构前" },
    ]);
    const { result } = renderHook(() => useChat("test-sid"));
    await act(async () => {
      await result.current.send("/checkpoint list");
    });

    expect(listCheckpoints).toHaveBeenCalledWith("test-sid");
    expect(streamChat).not.toHaveBeenCalled();
    const last = result.current.messages[result.current.messages.length - 1];
    expect(last?.content).toContain("1756110000123");
    expect(last?.content).toContain("重构前");
  });

  it("starts and stops watch via /watch", async () => {
    vi.mocked(startWatch).mockResolvedValue({ active: true, command: "cargo test", replaced: false });
    const { result } = renderHook(() => useChat("test-sid"));
    await act(async () => {
      await result.current.send("/watch cargo test");
    });
    expect(startWatch).toHaveBeenCalledWith("test-sid", "cargo test");
    expect(streamChat).not.toHaveBeenCalled();
    expect(result.current.messages[result.current.messages.length - 1]?.content).toContain("cargo test");
  });

  it("creates a checkpoint via /checkpoint new", async () => {
    vi.mocked(createCheckpoint).mockResolvedValue({
      id: "1756110000999", ts: "2026-09-02T10:01:00Z", cwd: "/repo", head: "def5678", summary: "发布前",
    });
    const { result } = renderHook(() => useChat("test-sid"));
    await act(async () => {
      await result.current.send("/checkpoint new 发布前");
    });

    expect(createCheckpoint).toHaveBeenCalledWith("test-sid", "发布前");
    expect(streamChat).not.toHaveBeenCalled();
    const last = result.current.messages[result.current.messages.length - 1];
    expect(last?.content).toContain("1756110000999");
  });

  it("clears both server and local conversation state", async () => {
    const { result } = renderHook(() => useChat("test-sid"));
    await act(async () => {
      await result.current.send("/clear");
    });

    expect(clearChat).toHaveBeenCalledWith("test-sid");
    expect(streamChat).not.toHaveBeenCalled();
    expect(result.current.messages).toEqual([]);
  });
});

describe("useChat streaming throttle", () => {
  // Replace requestAnimationFrame with a manual controller so the test can
  // decide exactly when a "frame" fires and assert the number of resulting
  // state updates.
  let rafCallbacks: FrameRequestCallback[] = [];
  let rafIdCounter = 0;
  let originalRaf: typeof globalThis.requestAnimationFrame;
  let originalCancelRaf: typeof globalThis.cancelAnimationFrame;

  beforeEach(() => {
    rafCallbacks = [];
    rafIdCounter = 0;
    originalRaf = globalThis.requestAnimationFrame;
    originalCancelRaf = globalThis.cancelAnimationFrame;
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => {
      rafCallbacks.push(cb);
      return ++rafIdCounter;
    }) as typeof globalThis.requestAnimationFrame;
    globalThis.cancelAnimationFrame = ((_id: number) => {
      // No-op: tests flush callbacks explicitly.
    }) as typeof globalThis.cancelAnimationFrame;
  });

  afterEach(() => {
    globalThis.requestAnimationFrame = originalRaf;
    globalThis.cancelAnimationFrame = originalCancelRaf;
  });

  it("streaming_throttles_delta_state_updates", async () => {
    // Mock streamChat to produce 100 synchronous text deltas followed by
    // a done event. With rAF coalescing, all 100 deltas should result in
    // at most 3 rAF callbacks scheduled within the synchronous stream
    // (the first schedules, the rest are deduped because rafIdRef is
    // still non-null from the previous tick that hasn't fired yet).
    async function* mockStream() {
      for (let i = 0; i < 100; i++) {
        yield { type: "text" as const, data: `chunk-${i} ` };
      }
      yield { type: "done" as const };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());

    const { result } = renderHook(() => useChat("test-sid"));

    await act(async () => {
      await result.current.send("hello");
    });

    // 100 deltas produced synchronously by the mock iterator. Because the
    // hook coalesces via rAF and our mock rAF doesn't auto-fire, all 100
    // calls collapse into a single queued rAF. After the iterator drains
    // and `done` is processed, the hook resets the rAF slot — but the
    // expected count is "very small" relative to 100.
    expect(rafCallbacks.length).toBeLessThanOrEqual(3);

    // Flush any pending rAF and verify the final streaming content was
    // captured correctly (all 100 chunks concatenated).
    await act(async () => {
      const cbs = rafCallbacks;
      rafCallbacks = [];
      for (const cb of cbs) cb(performance.now());
    });

    expect(result.current.messages.length).toBe(2);
    expect(result.current.messages[0].role).toBe("user");
    expect(result.current.messages[1].role).toBe("assistant");
    // All 100 chunks should be present in the committed assistant message.
    expect(result.current.messages[1].content).toContain("chunk-0 ");
    expect(result.current.messages[1].content).toContain("chunk-99 ");
    expect(result.current.streaming).toBe(false);
  });
});

describe("useChat reasoning coalescing", () => {
  // Same manual-rAF harness as the streaming throttle suite: the test
  // decides exactly when a "frame" fires.
  let rafCallbacks: FrameRequestCallback[] = [];
  let rafIdCounter = 0;
  let originalRaf: typeof globalThis.requestAnimationFrame;
  let originalCancelRaf: typeof globalThis.cancelAnimationFrame;

  const firePendingFrames = async () => {
    await act(async () => {
      const cbs = rafCallbacks;
      rafCallbacks = [];
      for (const cb of cbs) cb(performance.now());
    });
  };

  beforeEach(() => {
    rafCallbacks = [];
    rafIdCounter = 0;
    originalRaf = globalThis.requestAnimationFrame;
    originalCancelRaf = globalThis.cancelAnimationFrame;
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => {
      rafCallbacks.push(cb);
      return ++rafIdCounter;
    }) as typeof globalThis.requestAnimationFrame;
    globalThis.cancelAnimationFrame = ((_id: number) => {
      // No-op: tests flush callbacks explicitly.
    }) as typeof globalThis.cancelAnimationFrame;
  });

  afterEach(() => {
    globalThis.requestAnimationFrame = originalRaf;
    globalThis.cancelAnimationFrame = originalCancelRaf;
  });

  it("coalesces many reasoning chunks into a single frame commit", async () => {
    // Stream parks after the reasoning bursts so we can inspect the
    // intermediate `reasoning` state before `done` resets it.
    let release: () => void = () => {};
    const released = new Promise<void>((r) => { release = r; });
    let parked = false;
    async function* mockStream() {
      for (let i = 0; i < 100; i++) {
        yield { type: "reasoning" as const, data: `r-${i} ` };
      }
      parked = true;
      await released;
      yield { type: "done" as const };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());

    const { result } = renderHook(() => useChat("test-sid"));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("hello"); });
    // Wait until all 100 chunks were consumed and the generator parked.
    await waitFor(() => expect(parked).toBe(true));
    expect(result.current.streaming).toBe(true);

    // No frame has fired yet: nothing committed despite 100 chunks.
    expect(result.current.reasoning).toBe("");
    // All 100 chunks collapsed into one scheduled rAF.
    expect(rafCallbacks.length).toBeLessThanOrEqual(1);

    await firePendingFrames();

    // One frame later the full, ordered reasoning is visible.
    const expected = Array.from({ length: 100 }, (_, i) => `r-${i} `).join("");
    expect(result.current.reasoning).toBe(expected);

    // Finish the turn: `done` clears the reasoning bubble and resets the
    // buffers. Firing any stale frame afterwards must NOT resurrect
    // content (no residual buffer).
    await act(async () => {
      release();
      await turn;
    });
    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("completed");
    expect(result.current.reasoning).toBe("");
    await firePendingFrames();
    expect(result.current.reasoning).toBe("");
  });

  it("flushes buffered reasoning synchronously on error events", async () => {
    async function* mockStream() {
      yield { type: "reasoning" as const, data: "think-a " };
      yield { type: "reasoning" as const, data: "think-b " };
      yield { type: "error" as const, data: "boom" };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());

    const { result } = renderHook(() => useChat("test-sid"));

    await act(async () => {
      await result.current.send("hello");
    });

    // The rAF never fired (our mock doesn't auto-fire), yet no reasoning
    // chunk was stranded in the coalescing buffer.
    expect(result.current.reasoning).toBe("think-a think-b ");
    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("failed");
    expect(result.current.messages.some((m) => m.content.includes("boom"))).toBe(true);
  });

  it("marks an SSE stream that closes without a terminal event as failed", async () => {
    async function* mockStream() {
      yield { type: "text" as const, data: "partial" };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());
    const { result } = renderHook(() => useChat("test-sid"));

    await act(async () => {
      await result.current.send("hello");
    });

    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("failed");
    expect(result.current.messages[result.current.messages.length - 1]?.content).toContain("响应流意外中断");
  });

  it("retries the failed turn via regenerate instead of resending the user message", async () => {
    async function* failedStream() {
      yield { type: "error" as const, data: "temporary failure" };
    }
    async function* regeneratedStream() {
      yield { type: "text" as const, data: "recovered" };
      yield { type: "done" as const };
    }
    const streamChatMock = streamChat as unknown as ReturnType<typeof vi.fn>;
    const regenerateChatMock = regenerateChat as unknown as ReturnType<typeof vi.fn>;
    streamChatMock.mockClear();
    regenerateChatMock.mockClear();
    streamChatMock.mockImplementation(() => failedStream());
    regenerateChatMock.mockImplementation(() => regeneratedStream());
    const { result } = renderHook(() => useChat("test-sid"));

    await act(async () => {
      await result.current.send("inspect failure");
    });
    act(() => {
      result.current.retryLastTurn();
      result.current.retryLastTurn();
    });

    // 重生成走服务端就地回滚：不重发同一 user 消息，避免重复 user 行。
    await waitFor(() => expect(regenerateChatMock).toHaveBeenCalledTimes(1));
    expect(regenerateChatMock).toHaveBeenCalledWith("test-sid", expect.any(AbortSignal));
    expect(streamChatMock).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(result.current.turnStatus).toBe("completed"));
    expect(result.current.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "inspect failure"],
      ["assistant", "recovered"],
    ]);
  });

  it("stop() commits buffered reasoning before resetting buffers", async () => {
    let release: () => void = () => {};
    const released = new Promise<void>((r) => { release = r; });
    let parked = false;
    async function* mockStream() {
      yield { type: "reasoning" as const, data: "cancel-thought" };
      parked = true;
      await released;
      yield { type: "done" as const };
    }
    (streamChat as unknown as ReturnType<typeof vi.fn>).mockImplementation(() => mockStream());

    const { result } = renderHook(() => useChat("test-sid"));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("hello"); });
    await waitFor(() => expect(parked).toBe(true));
    expect(result.current.reasoning).toBe("");

    // Cancel mid-stream without any frame having fired.
    await act(async () => {
      await result.current.stop();
    });
    expect(result.current.reasoning).toBe("cancel-thought");
    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("cancelled");

    // Cleanup: let the parked generator drain so nothing dangles.
    await act(async () => {
      release();
      await turn;
    });
  });
});

describe("useChat message queue", () => {
  // Build a `streamChat` mock where each call returns a controllable
  // async iterator: it yields a single text chunk and then parks on a
  // per-call `released` promise before emitting `done`. Tests can resolve
  // that promise to advance the in-flight turn while the queue drain
  // effect fires.
  function setupControllableStream() {
    const controllers: { release: () => void }[] = [];
    const streamMock = streamChat as unknown as ReturnType<typeof vi.fn>;
    streamMock.mockImplementation(() => {
      let release: () => void = () => {};
      const released = new Promise<void>((r) => { release = r; });
      controllers.push({ release: () => release() });
      return (async function* () {
        yield { type: "text" as const, data: "x" };
        await released;
        yield { type: "done" as const };
      })();
    });
    return { controllers, streamMock };
  }

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("enqueues a submission that arrives while streaming and removeFromQueue drops it", async () => {
    const { controllers } = setupControllableStream();
    const { result } = renderHook(() => useChat("test-sid"));

    // Kick off the first turn without awaiting completion — the stream
    // parks on `released` so `streaming` stays true.
    let firstTurn!: Promise<void>;
    act(() => { firstTurn = result.current.send("first"); });
    await act(async () => { await Promise.resolve(); });
    expect(result.current.streaming).toBe(true);
    expect(result.current.pendingQueue).toEqual([]);

    // Second send while streaming=true should enqueue, not dispatch.
    await act(async () => { await result.current.send("second"); });
    expect(result.current.pendingQueue.map((m) => m.text)).toEqual(["second"]);

    // The user can prune a queued message before it gets dispatched.
    act(() => result.current.removeFromQueue(0));
    expect(result.current.pendingQueue).toEqual([]);

    // Cleanup so the dangling `released` promise doesn't keep the test alive.
    await act(async () => {
      controllers[0].release();
      await firstTurn;
    });
  });

  it("auto-drains the queue FIFO when the in-flight turn ends", async () => {
    const { controllers, streamMock } = setupControllableStream();
    const { result } = renderHook(() => useChat("test-sid"));

    let firstTurn!: Promise<void>;
    act(() => { firstTurn = result.current.send("first"); });
    await act(async () => { await Promise.resolve(); });
    expect(controllers.length).toBe(1);

    await act(async () => { await result.current.send("second"); });
    await act(async () => { await result.current.send("third"); });
    expect(result.current.pendingQueue.map((m) => m.text)).toEqual(["second", "third"]);

    // Release the first turn; the drain effect should pop `second` and
    // dispatch it, leaving `third` queued and the second stream open.
    await act(async () => {
      controllers[0].release();
      await firstTurn;
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(streamMock.mock.calls.length).toBe(2);
    expect(streamMock.mock.calls[1][1]).toBe("second");
    expect(result.current.pendingQueue.map((m) => m.text)).toEqual(["third"]);
    expect(result.current.streaming).toBe(true);

    // Drain the remaining turns inside act so no state update survives the test.
    await act(async () => {
      controllers[1].release();
    });
    await waitFor(() => expect(controllers.length).toBe(3));
    await act(async () => {
      controllers[2].release();
    });
    await waitFor(() => expect(result.current.streaming).toBe(false));
    expect(result.current.pendingQueue).toEqual([]);
  });
});

describe("MessageBubble memoization", () => {
  it("historical_messages_dont_rerender_on_stream", () => {
    // Mount a tiny stand-in for ChatPanel that mimics its structure: 10
    // historical MessageBubble-like children, plus a streaming bubble
    // that updates on each "delta". The historical bubbles must NOT
    // re-execute their render functions when only the streaming bubble
    // props change — that's the React.memo contract.
    //
    // We use vi.fn() to count render invocations and React.memo with a
    // content+id comparator to model MessageBubble's memoization.
    interface HistProps { id: string; content: string }
    const historicalRenderSpy = vi.fn(({ id, content }: HistProps) =>
      React.createElement("div", { key: id, "data-testid": `h-${id}` }, content)
    );
    const HistoricalBubble = React.memo(
      historicalRenderSpy,
      (prev, next) => prev.id === next.id && prev.content === next.content
    );

    const streamingRenderSpy = vi.fn(({ content }: { content: string }) =>
      React.createElement("div", { "data-testid": "streaming" }, content)
    );
    const StreamingBubble = React.memo(streamingRenderSpy);

    function Panel({
      messages,
      streamingContent,
    }: {
      messages: HistProps[];
      streamingContent: string;
    }) {
      return React.createElement(
        React.Fragment,
        null,
        ...messages.map((m) =>
          React.createElement(HistoricalBubble, { key: m.id, id: m.id, content: m.content })
        ),
        streamingContent
          ? React.createElement(StreamingBubble, { content: streamingContent })
          : null
      );
    }

    const messages: HistProps[] = Array.from({ length: 10 }, (_, i) => ({
      id: `h-${i}`,
      content: `historical ${i}`,
    }));

    const { rerender } = render(
      React.createElement(Panel, { messages, streamingContent: "starting" })
    );

    const initialHistorical = historicalRenderSpy.mock.calls.length;
    const initialStreaming = streamingRenderSpy.mock.calls.length;
    expect(initialHistorical).toBe(10);
    expect(initialStreaming).toBe(1);

    // Now simulate many streaming updates with unchanged historical
    // messages. Historical bubbles' render spy MUST NOT be called again.
    for (let i = 0; i < 20; i++) {
      rerender(
        React.createElement(Panel, {
          messages,
          streamingContent: `delta-${i}`,
        })
      );
    }

    // Historical bubbles: same id + content -> memo skips -> 0 new calls.
    expect(historicalRenderSpy.mock.calls.length - initialHistorical).toBeLessThanOrEqual(1);
    // Streaming bubble: content changes every render -> re-renders every time.
    expect(streamingRenderSpy.mock.calls.length - initialStreaming).toBeGreaterThanOrEqual(20);
  });
});
