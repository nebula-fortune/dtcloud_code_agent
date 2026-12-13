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
      // 副槽（两路并列）不参与 ChatPanel 渲染，测试里给个空壳即可。
      secondary: {} as never,
      sessionId: undefined,
      switchSession: vi.fn(),
      newSession: vi.fn(),
      messages: [],
      turnStatus: "running",
      turnSummary: null,
      planArtifact: null,
      activeTool: null,
      streaming: true,
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [],
      elapsed: 2,
      formatElapsed: () => "00:02",
      pendingQueue: [
        { id: "q-1", text: "检查 API" },
        { id: "q-2", text: "运行测试" },
      ],
      removeFromQueue,
      retryLastTurn,
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      applyPlan: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });
  });

  it("shows queued messages and lets the user remove one", () => {
    render(<ChatPanel />);

    const queue = screen.getByLabelText("chat.queue.ariaLabel");
    expect(queue).toHaveTextContent("检查 API");
    expect(queue).toHaveTextContent("运行测试");

    const removeButtons = screen.getAllByRole("button", { name: "chat.queue.remove" });
    fireEvent.click(removeButtons[1]!);
    expect(removeFromQueue).toHaveBeenCalledWith(1);
  });

  it("limits long histories and reveals earlier messages on demand", () => {
    vi.mocked(useChat).mockReturnValue({
      // 副槽（两路并列）不参与 ChatPanel 渲染，测试里给个空壳即可。
      secondary: {} as never,
      sessionId: undefined,
      switchSession: vi.fn(),
      newSession: vi.fn(),
      messages: Array.from({ length: 65 }, (_, index) => ({ id: `m-${index + 1}`, role: "assistant" as const, content: `历史 ${index + 1}` })),
      turnStatus: null,
      turnSummary: null,
      planArtifact: null,
      activeTool: null,
      streaming: false,
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [],
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue,
      retryLastTurn,
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      applyPlan: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel />);
    expect(screen.queryByText("历史 1")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "chat.history.showEarlier" }));
    expect(screen.getByText("历史 1")).toBeInTheDocument();
    expect(screen.queryByText("历史 65")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "chat.history.showNewer" }));
    expect(screen.queryByText("历史 1")).not.toBeInTheDocument();
    expect(screen.getByText("历史 65")).toBeInTheDocument();
  });

  it("shows one completed timeline row with duration and failure summary", () => {
    vi.mocked(useChat).mockReturnValue({
      // 副槽（两路并列）不参与 ChatPanel 渲染，测试里给个空壳即可。
      secondary: {} as never,
      sessionId: undefined,
      switchSession: vi.fn(),
      newSession: vi.fn(),
      messages: [],
      turnStatus: "failed",
      turnSummary: null,
      planArtifact: null,
      activeTool: null,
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
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      applyPlan: vi.fn(),
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel />);

    expect(screen.getByText("cargo test")).toBeInTheDocument();
    expect(screen.getByText("1.5s")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("2 tests failed");
    expect(screen.getAllByText("cargo test")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "chat.retry" }));
    expect(retryLastTurn).toHaveBeenCalledTimes(1);
  });

  it("shows an auditable turn summary", () => {
    const onOpenChangeView = vi.fn();
    vi.mocked(useChat).mockReturnValue({
      // 副槽（两路并列）不参与 ChatPanel 渲染，测试里给个空壳即可。
      secondary: {} as never,
      sessionId: undefined,
      switchSession: vi.fn(),
      newSession: vi.fn(),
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
      planArtifact: null,
      activeTool: null,
      streaming: false,
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [],
      elapsed: 0,
      formatElapsed: () => "00:00",
      pendingQueue: [],
      removeFromQueue,
      retryLastTurn,
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      applyPlan: vi.fn(),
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

  it("reviews and applies a fresh plan handoff", () => {
    const applyPlan = vi.fn();
    vi.mocked(useChat).mockReturnValue({
      // 副槽（两路并列）不参与 ChatPanel 渲染，测试里给个空壳即可。
      secondary: {} as never,
      sessionId: undefined,
      switchSession: vi.fn(),
      newSession: vi.fn(),
      messages: [],
      turnStatus: "completed",
      turnSummary: null,
      activeTool: null,
      planArtifact: {
        content: "## 方案\n修改 src/app.ts 并运行测试",
        workspaceFingerprint: "baseline",
        createdAt: 1,
        status: "ready",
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
      regenerateLastTurn: vi.fn(),
      canRegenerate: false,
      pendingTurn: null,
      resumePendingTurn: vi.fn(),
      applyPlan,
      send: vi.fn(),
      stop: vi.fn(),
    });

    render(<ChatPanel mode="plan" />);
    expect(screen.getByRole("region", { name: "chat.plan.handoffAria" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "chat.plan.apply" }));
    expect(applyPlan).toHaveBeenCalledTimes(1);
  });
});

describe("ChatPanel 双路布局", () => {
  /** 构造一份完整的槽位桩：ChatPane 会读它大部分字段。 */
  const slotStub = (sessionId: string | undefined) => ({
    secondary: undefined as never,
    sessionId,
    switchSession: vi.fn(),
    newSession: vi.fn(),
    messages: [],
    turnStatus: null,
    turnSummary: null,
    planArtifact: null,
    activeTool: null,
    streaming: false,
    currentAssistant: "",
    reasoning: "",
    toolAnnotations: [],
    elapsed: 0,
    formatElapsed: () => "00:00",
    pendingQueue: [],
    removeFromQueue: vi.fn(),
    retryLastTurn: vi.fn(),
    regenerateLastTurn: vi.fn(),
    canRegenerate: false,
    pendingTurn: null,
    resumePendingTurn: vi.fn(),
    applyPlan: vi.fn(),
    send: vi.fn(),
    stop: vi.fn(),
  });

  beforeEach(() => {
    // 布局是持久化的：不清掉会串到下一个用例。
    window.localStorage.clear();
    vi.mocked(useChat).mockReturnValue({
      ...slotStub("s1"),
      secondary: slotStub("s2"),
    } as never);
  });

  it("默认标签模式只渲染一路", () => {
    render(<ChatPanel />);
    expect(screen.getByTestId("chat-pane-primary")).toBeInTheDocument();
    expect(screen.queryByTestId("chat-pane-secondary")).toBeNull();
    // 有副槽时并排是可点的。
    expect(screen.getByTestId("chat-layout-columns")).not.toBeDisabled();
  });

  it("选左右并排后同时渲染两路", () => {
    render(<ChatPanel />);
    fireEvent.click(screen.getByTestId("chat-layout-columns"));

    expect(screen.getByTestId("chat-pane-layout-columns")).toBeInTheDocument();
    expect(screen.getByTestId("chat-pane-primary")).toBeInTheDocument();
    expect(screen.getByTestId("chat-pane-secondary")).toBeInTheDocument();
  });

  it("选上下堆叠后两路纵向排列", () => {
    render(<ChatPanel />);
    fireEvent.click(screen.getByTestId("chat-layout-rows"));

    const container = screen.getByTestId("chat-pane-layout-rows");
    expect(container.className).toContain("flex-col");
    expect(screen.getByTestId("chat-pane-secondary")).toBeInTheDocument();
  });

  it("只有一路会话时并排与堆叠置灰", () => {
    vi.mocked(useChat).mockReturnValue({
      ...slotStub("s1"),
      // 副槽没有会话：并排会留一个空格子，所以按钮置灰。
      secondary: slotStub(undefined),
    } as never);

    render(<ChatPanel />);
    expect(screen.getByTestId("chat-layout-columns")).toBeDisabled();
    expect(screen.getByTestId("chat-layout-rows")).toBeDisabled();
  });
});
