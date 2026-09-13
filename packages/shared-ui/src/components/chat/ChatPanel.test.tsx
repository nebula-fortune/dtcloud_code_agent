import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ChatPanel } from "./ChatPanel";
import type { ChatPanelChatState } from "./ChatPanel";
import type { Message, ToolAnnotation } from "../../types/chat";
import type { TurnSummary } from "../../types/turn";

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
});
