import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChatPanel } from "./ChatPanel";
import type { ChatPanelChatState } from "./ChatPanel";
import type { Message, ToolAnnotation } from "../../types/chat";
import type { TurnSummary } from "../../types/turn";

afterEach(() => {
  delete (HTMLElement.prototype as { scrollTo?: unknown }).scrollTo;
  delete (window as { matchMedia?: unknown }).matchMedia;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** jsdom 没有 Element#scrollTo；补一个可断言的替身。 */
function stubElementScrollTo() {
  const scrollTo = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollTo", {
    configurable: true,
    writable: true,
    value: scrollTo,
  });
  return scrollTo;
}

const formatElapsed = (seconds: number) => `00:${seconds.toString().padStart(2, "0")}`;

function message(partial: Partial<Message> & { id: string }): Message {
  return { role: "user", content: "", ...partial };
}

function chatState(overrides: Partial<ChatPanelChatState> = {}): ChatPanelChatState {
  return {
    messages: [],
    turnStatus: null,
    streaming: false,
    streamingContent: "",
    toolAnnotations: [],
    turnSummary: null,
    activeTool: null,
    reasoning: "",
    elapsed: 0,
    formatElapsed,
    pendingQueue: [],
    removeFromQueue: vi.fn(),
    retryLastTurn: vi.fn(),
    ...overrides,
  };
}

function renderPanel(chat: ChatPanelChatState, props: Record<string, unknown> = {}) {
  return render(
    <ChatPanel
      chat={chat}
      input={<input aria-label="composer" />}
      emptyState={<div>空状态插槽</div>}
      {...props}
    />,
  );
}

const summary: TurnSummary = {
  duration_ms: 3200,
  rounds: 2,
  tool_calls: 2,
  prompt_tokens: 100,
  completion_tokens: 40,
  cached_tokens: 0,
  files_changed: ["src/main.rs", "README.md"],
  commands: [
    { command: "cargo test", success: true, is_test: true },
    { command: "cargo clippy", success: false, is_test: false },
  ],
};

describe("ChatPanel", () => {
  it("renders the empty-state slot when there are no messages", () => {
    renderPanel(chatState());
    expect(screen.getByText("空状态插槽")).toBeVisible();
  });

  it("renders conversation messages instead of the empty state", () => {
    renderPanel(
      chatState({
        messages: [
          message({ id: "u1", role: "user", content: "帮我修个 bug" }),
          message({ id: "a1", role: "assistant", content: "好的，先看测试。" }),
        ],
      }),
    );
    expect(screen.queryByText("空状态插槽")).toBeNull();
    expect(screen.getByText("帮我修个 bug")).toBeVisible();
    expect(screen.getByText("好的，先看测试。")).toBeVisible();
  });

  it("shows the streaming draft and thinking status with elapsed time", () => {
    renderPanel(chatState({ streaming: true, streamingContent: "正在生成", turnStatus: "running", elapsed: 7 }));
    expect(screen.getByText("正在生成")).toBeVisible();
    expect(screen.getByText("思考中 00:07")).toBeVisible();
  });

  it("renders streaming output as markdown once the throttle window elapses", async () => {
    const { container } = renderPanel(
      chatState({ streaming: true, turnStatus: "running", streamingContent: "**加粗** 与 `code`" }),
    );

    // 首帧先给纯文本兜底，节流窗口到期后替换为渲染结果。
    await waitFor(() => expect(container.querySelector(".md-content strong")).not.toBeNull());
    expect(container.querySelector(".md-content strong")?.textContent).toBe("加粗");
    expect(container.querySelector(".md-content code")?.textContent).toBe("code");
  });

  it("shows the active tool with live duration while streaming", () => {
    renderPanel(
      chatState({
        streaming: true,
        turnStatus: "running",
        activeTool: { name: "read_file", startedAt: Date.now() - 2000 },
      }),
    );
    expect(screen.getByText(/read_file · 00:0\d/)).toBeVisible();
  });

  it("offers retry after a failed turn and wires the callback", () => {
    const retry = vi.fn();
    renderPanel(chatState({ turnStatus: "failed", retryLastTurn: retry }));
    fireEvent.click(screen.getByRole("button", { name: "重试上一轮" }));
    expect(retry).toHaveBeenCalledTimes(1);
  });

  it("offers regenerate only on the last assistant bubble when supported", () => {
    const regenerate = vi.fn();
    renderPanel(
      chatState({
        messages: [
          message({ id: "u1", role: "user", content: "q1" }),
          message({ id: "a1", role: "assistant", content: "a1" }),
          message({ id: "u2", role: "user", content: "q2" }),
          message({ id: "a2", role: "assistant", content: "a2" }),
        ],
        turnStatus: "completed",
        regenerateLastTurn: regenerate,
        canRegenerate: true,
      }),
    );

    const buttons = screen.getAllByRole("button", { name: "重新生成" });
    expect(buttons).toHaveLength(1);
    fireEvent.click(buttons[0]!);
    expect(regenerate).toHaveBeenCalledTimes(1);
  });

  it("renders the tool timeline with per-tool outcome and failure alert", () => {
    const annotations: ToolAnnotation[] = [
      { id: "t1", label: "bash", type: "result", success: true, durationMs: 800 },
      { id: "t2", label: "edit_file", type: "result", success: false, durationMs: 120, summary: "路径越界" },
    ];
    renderPanel(chatState({ toolAnnotations: annotations, turnStatus: "failed" }));
    // 失败存在时时间线自动展开（details open），条目与告警直接可见。
    expect(screen.getByText("bash")).toBeVisible();
    expect(screen.getByText("edit_file")).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("路径越界");
  });

  it("renders the turn summary with files, commands and change-view hooks", () => {
    const onOpenChangeView = vi.fn();
    renderPanel(chatState({ turnStatus: "completed", turnSummary: summary }), { onOpenChangeView });
    fireEvent.click(screen.getByText(/查看更改/));
    expect(onOpenChangeView).toHaveBeenCalledWith("diff", summary.files_changed);
    // 打开摘要 details 后可见文件与命令清单。
    fireEvent.click(screen.getByText("本轮摘要"));
    expect(screen.getByTitle("src/main.rs")).toBeVisible();
    expect(screen.getByTitle("cargo clippy")).toBeVisible();
  });

  it("previews queued submissions and supports per-item removal", () => {
    const removeFromQueue = vi.fn();
    renderPanel(chatState({
      pendingQueue: [
        { id: "q-1", text: "第一条" },
        { id: "q-2", text: "第二条" },
      ],
      removeFromQueue,
    }));
    expect(screen.getByText("第一条")).toBeVisible();
    expect(screen.getByText("第二条")).toBeVisible();
    const removeButtons = screen.getAllByRole("button", { name: /移除排队消息/ });
    fireEvent.click(removeButtons[0]!);
    expect(removeFromQueue).toHaveBeenCalledWith(0);
  });

  it("returns to the latest window when a new user message arrives", () => {
    const history: Message[] = Array.from({ length: 70 }, (_, index) => message({
      id: `m${index}`,
      role: index % 2 === 0 ? "user" : "assistant",
      content: `历史 ${index}`,
    }));
    const view = renderPanel(chatState({ messages: history }));

    // 默认只渲染最近 60 条；点"显示更早"把窗口钉在历史区间。
    fireEvent.click(screen.getByRole("button", { name: "显示更早的 10 条消息" }));
    expect(screen.getByRole("button", { name: "显示较新的 10 条消息" })).toBeVisible();

    view.rerender(
      <ChatPanel
        chat={chatState({
          messages: [...history, message({ id: "new-user", role: "user", content: "刚发送的消息" })],
        })}
        input={<input aria-label="composer" />}
        emptyState={<div>空状态插槽</div>}
      />,
    );

    // 新用户消息落地后窗口复位到最新，钉住状态解除。
    expect(screen.getByText("刚发送的消息")).toBeVisible();
    expect(screen.queryByRole("button", { name: /显示较新的/ })).toBeNull();
  });

  it("summarizes image attachments in the queued preview", () => {
    renderPanel(chatState({
      pendingQueue: [{ id: "q-1", text: "data:image/png;base64,AAAA\n\n修一下这个" }],
    }));

    expect(screen.getByText("[图片] 修一下这个")).toBeVisible();
    expect(screen.queryByText(/base64/)).toBeNull();
  });

  it("scrolls back to the latest output when the user sends a message", async () => {
    const scrollTo = stubElementScrollTo();
    const history = [message({ id: "a1", role: "assistant", content: "旧回答" })];
    const view = renderPanel(chatState({ messages: history }));
    await waitFor(() => expect(scrollTo).toHaveBeenCalled());

    scrollTo.mockClear();
    view.rerender(
      <ChatPanel
        chat={chatState({
          messages: [...history, message({ id: "u2", role: "user", content: "新问题" })],
        })}
        input={<input aria-label="composer" />}
        emptyState={<div>空状态插槽</div>}
      />,
    );

    await waitFor(() =>
      expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "smooth" })),
    );
  });

  it("scrolls without animation while streaming so the viewport keeps up with tokens", async () => {
    const scrollTo = stubElementScrollTo();
    const panel = (content: string) => (
      <ChatPanel
        chat={chatState({ streaming: true, turnStatus: "running", streamingContent: content })}
        input={<input aria-label="composer" />}
        emptyState={<div>空状态插槽</div>}
      />
    );
    const view = render(panel("a"));

    await waitFor(() =>
      expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "auto" })),
    );

    scrollTo.mockClear();
    view.rerender(panel("ab"));
    await waitFor(() =>
      expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "auto" })),
    );
  });

  it("scrolls smoothly when idle", async () => {
    const scrollTo = stubElementScrollTo();
    renderPanel(chatState({ messages: [message({ id: "a1", role: "assistant", content: "先看测试。" })] }));

    await waitFor(() =>
      expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "smooth" })),
    );
  });

  it("honors prefers-reduced-motion for programmatic scrolling", async () => {
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: (query: string) => ({
        matches: query === "(prefers-reduced-motion: reduce)",
        media: query,
        onchange: null,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
        addListener: vi.fn(),
        removeListener: vi.fn(),
        dispatchEvent: vi.fn(),
      }),
    });
    const scrollTo = stubElementScrollTo();
    renderPanel(chatState({ messages: [message({ id: "a1", role: "assistant", content: "先看测试。" })] }));

    await waitFor(() =>
      expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "auto" })),
    );
  });
});
