import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { useChatCore, type ChatCoreBehavior, type ChatCoreText, type UseChatCoreOptions } from "./useChatCore";
import type { ChatStreamEvent, ChatTransport } from "../types/chat";
import type { TurnSummary } from "../types/turn";

interface MockTransport extends ChatTransport {
  send: ReturnType<typeof vi.fn>;
  cancel: ReturnType<typeof vi.fn>;
  clear: ReturnType<typeof vi.fn>;
  loadHistory: ReturnType<typeof vi.fn>;
  regenerate?: ReturnType<typeof vi.fn>;
}

function createMockTransport(): MockTransport {
  return {
    send: vi.fn(),
    cancel: vi.fn().mockResolvedValue(undefined),
    clear: vi.fn().mockResolvedValue(undefined),
    loadHistory: vi.fn().mockResolvedValue([]),
  };
}

const text: ChatCoreText = {
  formatErrorMessage: (detail) => `ERROR: ${detail}`,
  describeError: (error) => String(error),
  cancelledSuffix: () => "\n\n*[cancelled]*",
  cancelled: () => "cancelled",
  toolIncomplete: () => "incomplete",
  streamInterrupted: () => "interrupted",
};

/** webui 风格：rAF 合帧 + done 时 settle + stop 取已提交帧 + 拉流 await。 */
const webuiBehavior: ChatCoreBehavior = {
  settleToolsOnDone: true,
  dropRunningToolsOnStop: false,
  coalesceAnnotations: true,
  drainAfterLocalCommands: false,
  cancelOnUnmount: true,
  captureUnflushedTextOnStop: false,
  flushReasoningOnStop: true,
  awaitTurnCompletion: true,
};

/** 即时提交组合（coalesce=false 分支的回归覆盖；生产两端均已开启合帧）。 */
const desktopBehavior: ChatCoreBehavior = {
  settleToolsOnDone: false,
  dropRunningToolsOnStop: true,
  coalesceAnnotations: false,
  drainAfterLocalCommands: true,
  cancelOnUnmount: false,
  captureUnflushedTextOnStop: true,
  flushReasoningOnStop: false,
  awaitTurnCompletion: false,
};

function makeOptions(
  transport: MockTransport,
  overrides?: Partial<UseChatCoreOptions>,
): UseChatCoreOptions {
  return {
    transport,
    sessionId: "s1",
    perfScope: "test",
    text,
    behavior: webuiBehavior,
    ...overrides,
  };
}

/** 可控流：每段事件后 park，release() 后结束（默认补 done）。 */
function controllableStream(transport: MockTransport, events: ChatStreamEvent[] = []) {
  const controllers: { release: () => void }[] = [];
  transport.send.mockImplementation(() => {
    let release: () => void = () => {};
    const released = new Promise<void>((resolve) => { release = resolve; });
    controllers.push({ release: () => release() });
    return (async function* () {
      for (const event of events) yield event;
      await released;
      yield { type: "done" } as ChatStreamEvent;
    })();
  });
  return controllers;
}

const summary: TurnSummary = {
  duration_ms: 100,
  rounds: 1,
  tool_calls: 0,
  prompt_tokens: 10,
  completion_tokens: 5,
  cached_tokens: 0,
  files_changed: [],
  commands: [],
};

describe("useChatCore basic flow", () => {
  beforeEach(() => vi.clearAllMocks());

  it("initializes empty and loads history from the transport", async () => {
    const transport = createMockTransport();
    transport.loadHistory.mockResolvedValue([
      { role: "user", content: "old", id: "h-1" },
    ]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    await waitFor(() => expect(result.current.messages).toHaveLength(1));
    expect(result.current.turnStatus).toBeNull();
    expect(result.current.streaming).toBe(false);
  });

  it("切回时若缺口以终止事件收尾，则回放缺口内容", async () => {
    // 后台仍在跑的会话：切回时把缺口事件回放出来，用户才能看到「切走期间的输出」。
    const transport = createMockTransport();
    transport.loadHistory.mockResolvedValue([{ role: "user", content: "old", id: "h-1" }]);
    transport.loadEventsSince = vi.fn(async (_sid: string, afterSeq: number) => {
      // 切走时取水位：只回 head，不给事件。
      if (afterSeq === Number.MAX_SAFE_INTEGER) return { headSeq: 5, events: [] };
      // 切回时取缺口：文本 + 终止事件，构成可回放的完整一轮。
      return {
        headSeq: 7,
        events: [
          { type: "text", data: "后台产出" },
          { type: "done", data: {} },
        ] as never,
      };
    });

    const { result, rerender } = renderHook(
      ({ sid }: { sid: string }) => useChatCore(makeOptions(transport, { sessionId: sid })),
      { initialProps: { sid: "s1" } },
    );
    await waitFor(() => expect(result.current.messages).toHaveLength(1));

    // 切走 → 切回。
    rerender({ sid: "s2" });
    await waitFor(() =>
      expect(transport.loadEventsSince).toHaveBeenCalledWith("s1", Number.MAX_SAFE_INTEGER),
    );
    rerender({ sid: "s1" });

    // 缺口内容被追加为一条助手消息。
    await waitFor(() =>
      expect(result.current.messages.some((message) => message.content === "后台产出")).toBe(true),
    );
  });

  it("缺口未以终止事件收尾时不回放（避免误判中断）", async () => {
    const transport = createMockTransport();
    transport.loadHistory.mockResolvedValue([{ role: "user", content: "old", id: "h-1" }]);
    transport.loadEventsSince = vi.fn(async (_sid: string, afterSeq: number) => {
      if (afterSeq === Number.MAX_SAFE_INTEGER) return { headSeq: 5, events: [] };
      // 只有 text，没有 done：说明这一轮还在跑，回放会被判成「中断」并追加错误消息。
      return { headSeq: 6, events: [{ type: "text", data: "半截" }] as never };
    });

    const { result, rerender } = renderHook(
      ({ sid }: { sid: string }) => useChatCore(makeOptions(transport, { sessionId: sid })),
      { initialProps: { sid: "s1" } },
    );
    await waitFor(() => expect(result.current.messages).toHaveLength(1));

    rerender({ sid: "s2" });
    await waitFor(() =>
      expect(transport.loadEventsSince).toHaveBeenCalledWith("s1", Number.MAX_SAFE_INTEGER),
    );
    rerender({ sid: "s1" });

    // 等一拍，确认没有回放、也没有追加错误消息。
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(result.current.messages).toHaveLength(1);
    expect(result.current.messages.some((message) => message.content === "半截")).toBe(false);
  });

  it("切走再切回同一会话时恢复缓存，不重复拉历史", async () => {
    // 「切回来一片空白」是并行多会话最容易踩的体验问题：切回时若重新拉历史，
    // 会把后台尚未落盘的进度盖掉。缓存命中就必须跳过拉取。
    const transport = createMockTransport();
    transport.loadHistory.mockResolvedValue([{ role: "user", content: "old", id: "h-1" }]);
    const { result, rerender } = renderHook(
      ({ sid }: { sid: string }) => useChatCore(makeOptions(transport, { sessionId: sid })),
      { initialProps: { sid: "s1" } },
    );
    await waitFor(() => expect(result.current.messages).toHaveLength(1));
    expect(transport.loadHistory).toHaveBeenCalledTimes(1);

    // 切到另一个会话：这个会话没有缓存 → 正常拉历史。
    rerender({ sid: "s2" });
    await waitFor(() => expect(transport.loadHistory).toHaveBeenCalledTimes(2));

    // 切回来：命中缓存 → 恢复内容，且**不**再拉历史。
    rerender({ sid: "s1" });
    await waitFor(() => expect(result.current.messages).toHaveLength(1));
    expect(result.current.messages[0]?.content).toBe("old");
    expect(transport.loadHistory).toHaveBeenCalledTimes(2);
  });

  it("runs a turn: user message, streamed assistant message, summary, completed", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "text", data: "Hello " };
      yield { type: "text", data: "World" };
      yield { type: "turn_summary", data: summary };
      yield { type: "done" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    await act(async () => {
      await result.current.send("hi");
    });

    expect(transport.send).toHaveBeenCalledWith("hi", expect.objectContaining({ sessionId: "s1" }));
    expect(result.current.turnStatus).toBe("completed");
    expect(result.current.streaming).toBe(false);
    expect(result.current.streamingContent).toBe("");
    expect(result.current.turnSummary).toEqual(summary);
    expect(result.current.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "hi"],
      ["assistant", "Hello World"],
    ]);
  });

  it("marks a stream that closes without a terminal event as failed", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "text", data: "partial" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    await act(async () => {
      await result.current.send("hi");
    });

    expect(result.current.turnStatus).toBe("failed");
    expect(result.current.messages.at(-1)?.content).toBe("ERROR: interrupted");
  });

  it("handles transport exceptions as failed turns", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation((): AsyncIterable<ChatStreamEvent> => ({
      [Symbol.asyncIterator]() {
        return {
          next: () => Promise.reject(new Error("network down")),
        };
      },
    }));
    const onTurnFailed = vi.fn();
    const { result } = renderHook(() => useChatCore(makeOptions(transport, { onTurnFailed })));

    await act(async () => {
      await result.current.send("hi");
    });

    expect(result.current.turnStatus).toBe("failed");
    expect(result.current.messages.at(-1)?.content).toContain("network down");
    expect(onTurnFailed).toHaveBeenCalledWith(expect.stringContaining("network down"), undefined, "exception");
  });
});

describe("useChatCore tool annotations", () => {
  it("settles running tools on done when settleToolsOnDone is on", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "tool_call", data: { id: "c1", name: "shell", arguments: "{}" } };
      yield { type: "done" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    await act(async () => {
      await result.current.send("run");
    });

    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "c1",
      type: "result",
      success: false,
      summary: "incomplete",
    })]);
  });

  it("keeps running tools untouched on done when settleToolsOnDone is off", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "tool_call", data: { id: "c1", name: "shell", arguments: "{}" } };
      yield { type: "done" };
    })());
    const { result } = renderHook(() =>
      useChatCore(makeOptions(transport, { behavior: desktopBehavior }))
    );

    await act(async () => {
      await result.current.send("run");
    });

    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "c1",
      type: "call",
    })]);
  });

  it("commits annotations immediately when coalescing is off", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport, [
      { type: "tool_call", data: { id: "c1", name: "shell", arguments: "{}" } },
    ]);
    const { result } = renderHook(() =>
      useChatCore(makeOptions(transport, { behavior: desktopBehavior }))
    );

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("run"); });
    await waitFor(() => expect(result.current.streaming).toBe(true));
    // 即时模式：不等待任何帧即可读到注释。
    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "c1",
      type: "call",
      label: "shell",
    })]);

    await act(async () => {
      controllers[0]?.release();
      await turn;
    });
  });
});

describe("useChatCore queue", () => {
  beforeEach(() => vi.clearAllMocks());

  it("enqueues during streaming and drains FIFO after the turn ends", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport, [{ type: "text", data: "x" }]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    let firstTurn!: Promise<void>;
    act(() => { firstTurn = result.current.send("first"); });
    await act(async () => { await Promise.resolve(); });
    expect(result.current.streaming).toBe(true);

    await act(async () => { await result.current.send("second"); });
    await act(async () => { await result.current.send("third"); });
    expect(result.current.pendingQueue.map((item) => item.text)).toEqual(["second", "third"]);
    // 队列元素带稳定 id（渲染 key），同前缀文本不再碰撞。
    expect(new Set(result.current.pendingQueue.map((item) => item.id)).size).toBe(2);

    await act(async () => {
      controllers[0]?.release();
      await firstTurn;
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(transport.send).toHaveBeenCalledTimes(2);
    expect(transport.send.mock.calls[1]?.[0]).toBe("second");
    expect(result.current.pendingQueue.map((item) => item.text)).toEqual(["third"]);

    await act(async () => { controllers[1]?.release(); });
    await waitFor(() => expect(controllers.length).toBe(3));
    await act(async () => { controllers[2]?.release(); });
    await waitFor(() => expect(result.current.streaming).toBe(false));
    expect(result.current.pendingQueue).toEqual([]);
  });

  it("drains after a locally intercepted command when drainAfterLocalCommands is on", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport);
    const { result } = renderHook(() =>
      useChatCore(makeOptions(transport, {
        behavior: desktopBehavior,
        interceptCommand: (trimmed, helpers) => {
          if (trimmed === "/help") {
            helpers.appendMessage("assistant", "help text", "sys");
            return true;
          }
          return false;
        },
      }))
    );

    let firstTurn!: Promise<void>;
    act(() => { firstTurn = result.current.send("task"); });
    await act(async () => { await Promise.resolve(); });
    expect(result.current.streaming).toBe(true);

    await act(async () => {
      await result.current.send("/help");
      await result.current.send("after");
    });
    expect(transport.send).toHaveBeenCalledTimes(1);
    expect(result.current.pendingQueue.map((item) => item.text)).toEqual(["/help", "after"]);

    await act(async () => {
      controllers[0]?.release();
      await firstTurn;
      await Promise.resolve();
      await Promise.resolve();
    });
    await waitFor(() => expect(transport.send).toHaveBeenCalledTimes(2));
    expect(transport.send.mock.calls[1]?.[0]).toBe("after");
    expect(result.current.pendingQueue).toEqual([]);

    // 收尾：放掉第二条流，避免悬挂的 generator 泄漏到后续测试。
    await act(async () => { controllers[1]?.release(); });
    await waitFor(() => expect(result.current.streaming).toBe(false));
  });

  it("removeFromQueue drops a queued item", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("first"); });
    await act(async () => { await Promise.resolve(); });
    await act(async () => { await result.current.send("second"); });
    act(() => result.current.removeFromQueue(0));
    expect(result.current.pendingQueue).toEqual([]);

    await act(async () => {
      controllers[0]?.release();
      await turn;
    });
  });
});

describe("useChatCore stop and retry", () => {
  beforeEach(() => vi.clearAllMocks());

  it("stop cancels the transport, saves partial output and settles tools (webui style)", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport, [
      { type: "tool_call", data: { id: "c1", name: "shell", arguments: "{}" } },
    ]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("write code"); });
    await waitFor(() => expect(result.current.streaming).toBe(true));

    await act(async () => {
      await result.current.stop();
    });

    expect(transport.cancel).toHaveBeenCalledWith("s1");
    expect(result.current.turnStatus).toBe("cancelled");
    expect(result.current.streaming).toBe(false);
    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "c1",
      type: "result",
      success: false,
      summary: "cancelled",
    })]);

    await act(async () => {
      controllers[0]?.release();
      await turn.catch(() => {});
    });
  });

  it("stop drops running tools and captures unflushed text (desktop style)", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport, [
      { type: "text", data: "partial code" },
      { type: "tool_call", data: { id: "c1", name: "shell", arguments: "{}" } },
    ]);
    const { result } = renderHook(() =>
      useChatCore(makeOptions(transport, { behavior: desktopBehavior }))
    );

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("write code"); });
    await waitFor(() => expect(result.current.streaming).toBe(true));

    await act(async () => {
      await result.current.stop();
    });

    expect(result.current.turnStatus).toBe("cancelled");
    // 未合帧的文本也被保存，并带取消后缀。
    expect(result.current.messages.at(-1)?.content).toBe("partial code\n\n*[cancelled]*");
    // 未完结工具被丢弃而非标记失败。
    expect(result.current.toolAnnotations).toEqual([]);

    await act(async () => {
      controllers[0]?.release();
      await turn.catch(() => {});
    });
  });

  it("retries the failed turn, applying retryMeta when provided", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "error", data: "temporary failure" };
    })());
    interface Meta { contextFiles?: string[]; mode?: string }
    const retryMeta = (meta: Meta | undefined): Meta | undefined =>
      (meta ? { contextFiles: meta.contextFiles } : undefined);
    const options: UseChatCoreOptions<Meta> = { ...makeOptions(transport), retryMeta };
    const { result } = renderHook(() => useChatCore<Meta>(options));

    await act(async () => {
      await result.current.send("inspect", { contextFiles: ["a.ts"], mode: "plan" });
    });
    expect(result.current.turnStatus).toBe("failed");

    act(() => {
      result.current.retryLastTurn();
      result.current.retryLastTurn();
    });

    await waitFor(() => expect(transport.send).toHaveBeenCalledTimes(2));
    // 第二次发送的 meta 被 retryMeta 改写：一次性的 mode 被丢弃。
    expect(transport.send.mock.calls[1]?.[1]).toMatchObject({
      meta: { contextFiles: ["a.ts"] },
    });
  });
});

describe("useChatCore regenerate", () => {
  beforeEach(() => vi.clearAllMocks());

  function regenerateTransport(events: ChatStreamEvent[]): MockTransport {
    const transport = createMockTransport();
    transport.regenerate = vi.fn(() =>
      (async function* (): AsyncGenerator<ChatStreamEvent> {
        for (const event of events) yield event;
      })(),
    );
    return transport;
  }

  it("streams a regenerated turn without appending a duplicate user message", async () => {
    const transport = regenerateTransport([
      { type: "text", data: "fresh answer" },
      { type: "done" },
    ]);
    transport.loadHistory.mockResolvedValue([
      { role: "user", content: "q1", id: "h-1" },
      { role: "assistant", content: "old answer", id: "h-2" },
    ]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    await waitFor(() => expect(result.current.messages).toHaveLength(2));
    expect(result.current.canRegenerate).toBe(true);

    await act(async () => {
      await result.current.regenerateLastTurn();
    });

    expect(transport.send).not.toHaveBeenCalled();
    expect(transport.regenerate).toHaveBeenCalledWith(expect.objectContaining({ sessionId: "s1" }));
    expect(result.current.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "q1"],
      ["assistant", "fresh answer"],
    ]);
    expect(result.current.turnStatus).toBe("completed");
  });

  it("trims trailing assistant and tool messages before regenerating", async () => {
    const transport = regenerateTransport([{ type: "done" }]);
    transport.loadHistory.mockResolvedValue([
      { role: "user", content: "q1", id: "h-1" },
      { role: "assistant", content: "a1", id: "h-2" },
      { role: "user", content: "q2", id: "h-3" },
      { role: "assistant", content: "a2", id: "h-4" },
      { role: "tool", content: "tool out", id: "h-5" },
    ]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    await waitFor(() => expect(result.current.messages).toHaveLength(5));

    await act(async () => {
      await result.current.regenerateLastTurn();
    });

    expect(result.current.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "q1"],
      ["assistant", "a1"],
      ["user", "q2"],
    ]);
  });

  it("is a no-op when the transport does not support regenerate", async () => {
    const transport = createMockTransport();
    transport.loadHistory.mockResolvedValue([
      { role: "user", content: "q1", id: "h-1" },
    ]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    await waitFor(() => expect(result.current.messages).toHaveLength(1));
    expect(result.current.canRegenerate).toBe(false);

    await act(async () => {
      await result.current.regenerateLastTurn();
    });

    expect(transport.send).not.toHaveBeenCalled();
    expect(result.current.messages).toHaveLength(1);
    expect(result.current.turnStatus).toBeNull();
  });

  it("retryLastTurn regenerates instead of resending when supported", async () => {
    const transport = regenerateTransport([
      { type: "text", data: "recovered" },
      { type: "done" },
    ]);
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "error", data: "boom" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    await act(async () => {
      await result.current.send("inspect");
    });
    expect(result.current.turnStatus).toBe("failed");
    expect(result.current.messages.map((m) => m.role)).toEqual(["user", "assistant"]);

    act(() => {
      result.current.retryLastTurn();
    });

    await waitFor(() => expect(transport.regenerate).toHaveBeenCalledTimes(1));
    expect(transport.send).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(result.current.turnStatus).toBe("completed"));
    expect(result.current.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "inspect"],
      ["assistant", "recovered"],
    ]);
  });
});

describe("useChatCore intercept and prepare", () => {
  beforeEach(() => vi.clearAllMocks());

  it("interceptCommand handles /clear locally without touching the stream", async () => {
    const transport = createMockTransport();
    const { result } = renderHook(() =>
      useChatCore(makeOptions(transport, {
        interceptCommand: async (trimmed, helpers) => {
          if (trimmed === "/clear") {
            await transport.clear?.("s1");
            helpers.resetConversation();
            return true;
          }
          return false;
        },
      }))
    );

    await act(async () => {
      await result.current.send("/clear");
    });

    expect(transport.clear).toHaveBeenCalledWith("s1");
    expect(transport.send).not.toHaveBeenCalled();
    expect(result.current.messages).toEqual([]);
  });

  it("prepareMessage may rewrite the outbound message or abort the dispatch", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "done" };
    })());
    const prepareMessage = vi.fn(async ({ text: t }: { text: string }) =>
      t === "local" ? null : `${t} [with-context]`
    );
    const { result } = renderHook(() =>
      useChatCore(makeOptions(transport, {
        prepareMessage: prepareMessage as UseChatCoreOptions["prepareMessage"],
      }))
    );

    await act(async () => {
      await result.current.send("local");
    });
    expect(transport.send).not.toHaveBeenCalled();
    // user 消息已落库，本地处理可以追加回复。
    expect(result.current.messages.map((m) => m.role)).toEqual(["user"]);

    await act(async () => {
      await result.current.send("real question");
    });
    expect(transport.send).toHaveBeenCalledWith(
      "real question [with-context]",
      expect.objectContaining({ sessionId: "s1" }),
    );
  });

  it("onTurnDone receives the final assistant text", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "text", data: "plan body" };
      yield { type: "done" };
    })());
    const onTurnDone = vi.fn();
    const { result } = renderHook(() => useChatCore(makeOptions(transport, { onTurnDone })));

    await act(async () => {
      await result.current.send("design");
    });

    expect(onTurnDone).toHaveBeenCalledWith("plan body", undefined);
  });
});

describe("useChatCore streaming throttle", () => {
  let rafCallbacks: FrameRequestCallback[] = [];
  let rafIdCounter = 0;
  let originalRaf: typeof globalThis.requestAnimationFrame | undefined;
  let originalCancelRaf: typeof globalThis.cancelAnimationFrame | undefined;

  beforeEach(() => {
    rafCallbacks = [];
    rafIdCounter = 0;
    originalRaf = globalThis.requestAnimationFrame;
    originalCancelRaf = globalThis.cancelAnimationFrame;
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => {
      rafCallbacks.push(cb);
      return ++rafIdCounter;
    }) as typeof globalThis.requestAnimationFrame;
    globalThis.cancelAnimationFrame = (() => {}) as typeof globalThis.cancelAnimationFrame;
    vi.clearAllMocks();
  });

  afterEach(() => {
    if (originalRaf) globalThis.requestAnimationFrame = originalRaf;
    else delete (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame;
    if (originalCancelRaf) globalThis.cancelAnimationFrame = originalCancelRaf;
    else delete (globalThis as { cancelAnimationFrame?: unknown }).cancelAnimationFrame;
  });

  it("coalesces many text deltas into a single frame commit", async () => {
    const transport = createMockTransport();
    let release: () => void = () => {};
    const released = new Promise<void>((resolve) => { release = resolve; });
    let parked = false;
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      for (let i = 0; i < 100; i += 1) yield { type: "text", data: `chunk-${i} ` };
      parked = true;
      await released;
      yield { type: "done" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("hello"); });
    await waitFor(() => expect(parked).toBe(true));

    // 100 个 chunk 全部折叠进一个待触发帧，尚未提交。
    expect(rafCallbacks.length).toBeLessThanOrEqual(1);
    expect(result.current.streamingContent).toBe("");

    await act(async () => {
      const cbs = rafCallbacks;
      rafCallbacks = [];
      for (const cb of cbs) cb(performance.now());
    });
    expect(result.current.streamingContent).toContain("chunk-0 ");
    expect(result.current.streamingContent).toContain("chunk-99 ");

    await act(async () => {
      release();
      await turn;
    });
    expect(result.current.turnStatus).toBe("completed");
    expect(result.current.streamingContent).toBe("");
    expect(result.current.messages.at(-1)?.content).toContain("chunk-99 ");
  });

  it("accumulates streamed chunks across multiple frame commits", async () => {
    const transport = createMockTransport();
    let releaseMore: () => void = () => {};
    let releaseDone: () => void = () => {};
    const moreReady = new Promise<void>((resolve) => { releaseMore = resolve; });
    const doneReady = new Promise<void>((resolve) => { releaseDone = resolve; });
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "text", data: "a" };
      await moreReady;
      yield { type: "text", data: "b" };
      yield { type: "text", data: "c" };
      await doneReady;
      yield { type: "done" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("hi"); });
    await waitFor(() => expect(result.current.streaming).toBe(true));

    // 第一帧提交首个 chunk。
    await act(async () => {
      const cbs = rafCallbacks;
      rafCallbacks = [];
      for (const cb of cbs) cb(performance.now());
    });
    expect(result.current.streamingContent).toBe("a");

    // 后续 chunk 在下一帧基于已提交内容继续累积，而不是从空串重来。
    await act(async () => { releaseMore(); });
    await waitFor(() => expect(rafCallbacks.length).toBeGreaterThan(0));
    await act(async () => {
      const cbs = rafCallbacks;
      rafCallbacks = [];
      for (const cb of cbs) cb(performance.now());
    });
    expect(result.current.streamingContent).toBe("abc");

    await act(async () => {
      releaseDone();
      await turn;
    });
    expect(result.current.messages.at(-1)?.content).toBe("abc");
  });

  it("flushes buffered reasoning synchronously on error events", async () => {
    const transport = createMockTransport();
    transport.send.mockImplementation(() => (async function* (): AsyncGenerator<ChatStreamEvent> {
      yield { type: "reasoning", data: "think-a " };
      yield { type: "reasoning", data: "think-b " };
      yield { type: "error", data: "boom" };
    })());
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));

    await act(async () => {
      await result.current.send("hello");
    });

    // rAF 从未触发，但 reasoning 没有滞留在合帧缓冲里。
    expect(result.current.reasoning).toBe("think-a think-b ");
    expect(result.current.turnStatus).toBe("failed");
  });

  it("cancels the backend turn on unmount when cancelOnUnmount is on", async () => {
    const transport = createMockTransport();
    const controllers = controllableStream(transport);
    const { result, unmount } = renderHook(() => useChatCore(makeOptions(transport)));

    let turn!: Promise<void>;
    act(() => { turn = result.current.send("hello"); });
    await waitFor(() => expect(result.current.streaming).toBe(true));

    unmount();
    expect(transport.cancel).toHaveBeenCalledWith("s1");

    // 收尾：放掉悬挂的流，让 generator 走完。
    controllers[0]?.release();
    await turn.catch(() => {});
  });
});

describe("pending turn resume", () => {
  it("loads pending turn on mount and clears it after resume", async () => {
    const transport = createMockTransport();
    transport.loadPendingTurn = vi.fn().mockResolvedValue({ input: "修复登录", started_at: "2026-09-02T10:00:00Z" });
    transport.resumeTurn = vi.fn().mockResolvedValue(true);
    transport.loadHistory.mockResolvedValue([{ role: "user", content: "[SYSTEM: …]", id: "h1" }]);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    await waitFor(() => {
      expect(result.current.pendingTurn?.input).toBe("修复登录");
    });
    await act(async () => {
      await result.current.resumePendingTurn();
    });
    expect(transport.resumeTurn).toHaveBeenCalledWith("s1");
    expect(result.current.pendingTurn).toBeNull();
    // 恢复后刷新历史以显示注入的恢复提示消息。
    await waitFor(() => {
      expect(result.current.messages.some((m) => m.content.includes("[SYSTEM:"))).toBe(true);
    });
  });

  it("keeps the banner when resume returns false", async () => {
    const transport = createMockTransport();
    transport.loadPendingTurn = vi.fn().mockResolvedValue({ input: "x", started_at: "t" });
    transport.resumeTurn = vi.fn().mockResolvedValue(false);
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    await waitFor(() => {
      expect(result.current.pendingTurn).not.toBeNull();
    });
    await act(async () => {
      await result.current.resumePendingTurn();
    });
    expect(result.current.pendingTurn).not.toBeNull();
  });

  it("stays null when transport lacks pending support", async () => {
    const transport = createMockTransport();
    const { result } = renderHook(() => useChatCore(makeOptions(transport)));
    expect(result.current.pendingTurn).toBeNull();
    expect(transport.loadPendingTurn).toBeUndefined();
  });
});
