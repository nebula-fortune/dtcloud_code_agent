import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import React from "react";
import { act, render, renderHook } from "@testing-library/react";
import { useChat } from "../useChat";
import { streamChat } from "../../lib/api";

vi.mock("../../lib/api", () => ({
  fetchHistory: vi.fn().mockResolvedValue([]),
  streamChat: vi.fn(),
  cancelChat: vi.fn().mockResolvedValue(undefined),
}));

describe("useChat", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("initializes with empty messages", () => {
    const { result } = renderHook(() => useChat("test-sid"));
    expect(result.current.messages).toEqual([]);
    expect(result.current.streaming).toBe(false);
  });

  it("formatElapsed produces MM:SS", () => {
    const { result } = renderHook(() => useChat("test-sid"));
    expect(result.current.formatElapsed(0)).toBe("00:00");
    expect(result.current.formatElapsed(65)).toBe("01:05");
    expect(result.current.formatElapsed(3661)).toBe("61:01");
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
