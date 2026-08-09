import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ChatPanel } from "./ChatPanel";
import { useChat } from "../../hooks/useChat";

// Module-level mock; per-test return value is set in `beforeEach` so the
// shared ChatPanel structure (scrolling) and the new queue preview tests
// can each pin a different `useChat` snapshot.
vi.mock("../../hooks/useChat");

describe("ChatPanel", () => {
  beforeEach(() => {
    vi.mocked(useChat).mockReturnValue({
      messages: [{ id: "m1", role: "assistant", content: "历史消息" }],
      turnStatus: "running",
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

  it("renders the queued-messages preview and calls removeFromQueue with the right index", () => {
    const removeFromQueue = vi.fn();
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "running",
      streaming: true,
      streamingContent: "",
      toolAnnotations: [],
      activeTool: null,
      reasoning: "",
      elapsed: 1,
      formatElapsed: () => "00:01",
      pendingQueue: ["alpha", "beta"],
      removeFromQueue,
      retryLastTurn: vi.fn(),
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
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel sessionId="session" onNewSession={vi.fn()} connected />);
    fireEvent.click(screen.getByRole("button", { name: "重试上一轮" }));

    expect(retryLastTurn).toHaveBeenCalledTimes(1);
  });
});
