import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useChat } from "../../hooks/useChat";
import { ChatPanel } from "./ChatPanel";

vi.mock("../../hooks/useChat");

describe("ChatPanel queue preview", () => {
  const removeFromQueue = vi.fn();
  const retryLastTurn = vi.fn();

  beforeEach(() => {
    removeFromQueue.mockReset();
    retryLastTurn.mockReset();
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "running",
      turnSummary: null,
      streaming: true,
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [],
      elapsed: 2,
      formatElapsed: () => "00:02",
      pendingQueue: ["检查 API", "运行测试"],
      removeFromQueue,
      retryLastTurn,
      send: vi.fn(),
      stop: vi.fn(),
    });
  });

  it("shows queued messages and lets the user remove one", () => {
    render(<ChatPanel />);

    const queue = screen.getByRole("region", { name: "chat.queue.ariaLabel" });
    expect(queue).toHaveTextContent("检查 API");
    expect(queue).toHaveTextContent("运行测试");

    const removeButtons = screen.getAllByRole("button", { name: "chat.queue.remove" });
    fireEvent.click(removeButtons[1]!);
    expect(removeFromQueue).toHaveBeenCalledWith(1);
  });

  it("shows one completed timeline row with duration and failure summary", () => {
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      turnStatus: "failed",
      turnSummary: null,
      streaming: false,
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [{
        id: "call-1",
        label: "cargo test",
        type: "result",
        success: false,
        durationMs: 1_500,
        summary: "2 tests failed",
      }],
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue,
      retryLastTurn,
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel />);

    expect(screen.getByText("cargo test")).toBeInTheDocument();
    expect(screen.getByText("1.5 s")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("2 tests failed");
    expect(screen.getAllByText("cargo test")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "chat.retry" }));
    expect(retryLastTurn).toHaveBeenCalledTimes(1);
  });

  it("shows an auditable turn summary", () => {
    const onOpenChangeView = vi.fn();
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
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [],
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue,
      retryLastTurn,
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel onOpenChangeView={onOpenChangeView} />);
    fireEvent.click(screen.getByText("chat.summary.title"));

    expect(screen.getByText("src/agent.rs")).toBeInTheDocument();
    expect(screen.getByText(/cargo test -p core/)).toBeInTheDocument();
    expect(screen.getByText("chat.summary.overview")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "chat.summary.viewChanges" }));
    fireEvent.click(screen.getByRole("button", { name: "chat.summary.reviewChanges" }));
    fireEvent.click(screen.getByRole("button", { name: "chat.summary.commitHistory" }));
    expect(onOpenChangeView).toHaveBeenNthCalledWith(1, "diff", ["src/agent.rs"]);
    expect(onOpenChangeView).toHaveBeenNthCalledWith(2, "review", ["src/agent.rs"]);
    expect(onOpenChangeView).toHaveBeenNthCalledWith(3, "git", ["src/agent.rs"]);
  });
});
