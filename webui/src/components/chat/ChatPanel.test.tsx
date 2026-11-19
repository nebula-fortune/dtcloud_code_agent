import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ChatPanel } from "./ChatPanel";
import { useChat } from "../../hooks/useChat";
import { branchSession } from "../../lib/api";

// Module-level mock; per-test return value is set in `beforeEach` so the
// shared ChatPanel structure (scrolling) and the new queue preview tests
// can each pin a different `useChat` snapshot.
vi.mock("../../hooks/useChat");
vi.mock("../../lib/api", () => ({ branchSession: vi.fn() }));

describe("ChatPanel", () => {
  beforeEach(() => {
    vi.mocked(useChat).mockReturnValue({
      messages: [{ id: "m1", role: "assistant", content: "历史消息" }],
      turnStatus: "running",
      turnSummary: null,
      streaming: true,
      streamingContent: "新消息",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 1,
      formatElapsed: () => "00:01",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });
  });

  it("lets the user return to the latest message after reading history", () => {
    const scrollTo = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { configurable: true, value: scrollTo });
    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    const scroller = screen.getByRole("log");
    Object.defineProperties(scroller, {
      scrollHeight: { configurable: true, value: 1000 },
      clientHeight: { configurable: true, value: 400 },
      scrollTop: { configurable: true, writable: true, value: 100 },
      scrollTo: { configurable: true, value: scrollTo },
    });

    fireEvent.scroll(scroller);
    fireEvent.click(screen.getByRole("button", { name: "查看最新消息" }));

    expect(scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: "smooth" });
  });

  it("coalesces streaming follow-scrolls into at most one scrollTo per frame", async () => {
    const scrollTo = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { configurable: true, value: scrollTo });
    const { rerender } = render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);

    // 挂载后的首次跟随滚动落定后再统计增量。
    await waitFor(() => expect(scrollTo).toHaveBeenCalled());
    scrollTo.mockClear();

    for (const content of ["新消息 1", "新消息 12", "新消息 123"]) {
      vi.mocked(useChat).mockReturnValue({
        messages: [{ id: "m1", role: "assistant", content: "历史消息" }],
        turnStatus: "running",
        turnSummary: null,
        streaming: true,
        streamingContent: content,
        toolAnnotations: [],
        activeTool: null,
        reasoning: "",
        elapsed: 1,
        formatElapsed: () => "00:01",
        pendingQueue: [],
        removeFromQueue: vi.fn(),
        retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
        send: vi.fn(),
        stop: vi.fn(),
      });
      rerender(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    }

    // 同一帧内的多次内容更新只排一次滚动，且不再同步触发 scrollTo。
    expect(scrollTo).not.toHaveBeenCalled();
    await waitFor(() => expect(scrollTo).toHaveBeenCalledTimes(1));
  });

  it("stops follow-scrolling during streaming once the user scrolls up", async () => {
    const scrollTo = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { configurable: true, value: scrollTo });
    const { rerender } = render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    await waitFor(() => expect(scrollTo).toHaveBeenCalled());
    scrollTo.mockClear();

    // 用户上翻（离底 500px > 96px 阈值）。
    const scroller = screen.getByRole("log");
    Object.defineProperties(scroller, {
      scrollHeight: { configurable: true, value: 1000 },
      clientHeight: { configurable: true, value: 400 },
      scrollTop: { configurable: true, writable: true, value: 100 },
    });
    fireEvent.scroll(scroller);

    vi.mocked(useChat).mockReturnValue({
      messages: [{ id: "m1", role: "assistant", content: "历史消息" }],
      turnStatus: "running",
      turnSummary: null,
      streaming: true,
      streamingContent: "更新后的新消息",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 1,
      formatElapsed: () => "00:01",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });
    rerender(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);

    // 等待数帧，确认流式更新不再触发自动滚动。
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 60));
    });
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it("limits long histories and reveals earlier messages on demand", () => {
    vi.mocked(useChat).mockReturnValue({
      messages: Array.from({ length: 65 }, (_, index) => ({ id: `m-${index + 1}`, role: "assistant" as const, content: `历史 ${index + 1}` })),
      turnStatus: null,
      turnSummary: null,
      streaming: false,
      streamingContent: "",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    expect(screen.queryByText("历史 1")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "显示更早的 5 条消息" }));
    expect(screen.getByText("历史 1")).toBeInTheDocument();
    expect(screen.queryByText("历史 65")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "显示较新的 5 条消息" }));
    expect(screen.queryByText("历史 1")).not.toBeInTheDocument();
    expect(screen.getByText("历史 65")).toBeInTheDocument();
  });

  it("renders the queued-messages preview and calls removeFromQueue with the right index", () => {
    const removeFromQueue = vi.fn();
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "running",
      turnSummary: null,
      streaming: true,
      streamingContent: "",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 1,
      formatElapsed: () => "00:01",
      pendingQueue: [
        { id: "q-1", text: "alpha" },
        { id: "q-2", text: "beta" },
      ],
      removeFromQueue,
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);

    expect(screen.getByText("已排队 · 2")).toBeInTheDocument();
    expect(screen.getByText("alpha")).toBeInTheDocument();
    expect(screen.getByText("beta")).toBeInTheDocument();

    const removeButtons = screen.getAllByRole("button", { name: /移除排队消息/ });
    fireEvent.click(removeButtons[0]);
    fireEvent.click(removeButtons[1]);
    expect(removeFromQueue).toHaveBeenNthCalledWith(1, 0);
    expect(removeFromQueue).toHaveBeenNthCalledWith(2, 1);
  });

  it("does not render the queued-messages preview when the queue is empty", () => {
    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    expect(screen.queryByLabelText(/已排队等待发送的消息/)).toBeNull();
  });

  it("offers retry for a failed turn", () => {
    const retryLastTurn = vi.fn();
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "failed",
      turnSummary: null,
      streaming: false,
      streamingContent: "",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 3,
      formatElapsed: () => "00:03",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn,
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    fireEvent.click(screen.getByRole("button", { name: "重试上一轮" }));

    expect(retryLastTurn).toHaveBeenCalledTimes(1);
  });

  it("keeps failed tool details visible after a turn ends", () => {
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "failed",
      turnSummary: null,
      streaming: false,
      streamingContent: "",
      toolAnnotations: [{
        id: "call-1",
        label: "bash",
        type: "result",
        success: false,
        durationMs: 120,
        summary: "command not found",
      }],
      activeTool: null,
      reasoning: "",
      elapsed: 1,
      formatElapsed: () => "00:01",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);

    expect(screen.getByText("已执行 1 个工具")).toBeInTheDocument();
    expect(screen.getByText("command not found")).toBeInTheDocument();
  });

  it("branches from a persisted historical message and switches sessions", async () => {
    const onSessionBranched = vi.fn();
    vi.mocked(branchSession).mockResolvedValue("branch-session");
    vi.mocked(useChat).mockReturnValue({
      messages: [{ id: "history-1", seq: 4, branchable: true, role: "assistant", content: "可分支回复" }],
      turnStatus: null,
      turnSummary: null,
      streaming: false,
      streamingContent: "",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(
      <ChatPanel
        sessionId="source-session"
        onNewSession={vi.fn()}
        onSessionBranched={onSessionBranched}
        connected
      />
    );
    fireEvent.click(screen.getByRole("button", { name: "从此处分支" }));

    await waitFor(() => expect(branchSession).toHaveBeenCalledWith("source-session", 4));
    expect(onSessionBranched).toHaveBeenCalledWith("branch-session");
  });

  it("renders changed files and test commands in the turn summary", () => {
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "completed",
      turnSummary: {
        duration_ms: 1_200,
        rounds: 2,
        tool_calls: 2,
        prompt_tokens: 800,
        completion_tokens: 200,
        cached_tokens: 400,
        files_changed: ["src/agent.rs"],
        commands: [{ command: "cargo test -p core", success: true, is_test: true }],
      },
      streaming: false,
      streamingContent: "",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue: vi.fn(),
      retryLastTurn: vi.fn(),
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    fireEvent.click(screen.getByText("本轮摘要"));

    expect(screen.getByText("src/agent.rs")).toBeInTheDocument();
    expect(screen.getByText("TEST cargo test -p core")).toBeInTheDocument();
    expect(screen.getByText(/1000 tokens/)).toBeInTheDocument();
  });
});
