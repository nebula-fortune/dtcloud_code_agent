import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MessageBubble } from "./MessageBubble";
import type { Message } from "../../types/chat";

function stubClipboard() {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  return writeText;
}

function assistantMessage(content: string, extra?: Partial<Message>): Message {
  return { id: "m1", role: "assistant", content, ...extra };
}

describe("MessageBubble", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("renders assistant markdown with a per-block code copy button", () => {
    render(<MessageBubble message={assistantMessage("```\nconst a = 1;\n```")} />);

    const copyButton = screen.getByRole("button", { name: "复制代码" });
    expect(copyButton).toHaveClass("md-code-copy");
    expect(document.querySelector(".md-content pre")).toHaveTextContent("const a = 1;");
  });

  it("copies a code block through the delegated click handler", async () => {
    const writeText = stubClipboard();
    render(<MessageBubble message={assistantMessage("```\nconst a = 1;\n```")} />);

    fireEvent.click(screen.getByRole("button", { name: "复制代码" }));

    await waitFor(() => expect(writeText).toHaveBeenCalledWith("const a = 1;"));
  });

  it("swaps the code-copy label to translated feedback instead of a glyph", async () => {
    stubClipboard();
    render(<MessageBubble message={assistantMessage("```\nconst a = 1;\n```")} />);

    fireEvent.click(screen.getByRole("button", { name: "复制代码" }));

    await waitFor(() =>
      expect(screen.getByRole("button", { name: "已复制" })).toHaveTextContent("已复制"),
    );
  });

  it("copies the whole message from the action button and shows feedback", async () => {
    const writeText = stubClipboard();
    render(<MessageBubble message={assistantMessage("**原文** 内容")} />);

    fireEvent.click(screen.getByRole("button", { name: "复制消息" }));

    await waitFor(() => expect(writeText).toHaveBeenCalledWith("**原文** 内容"));
    expect(screen.getByRole("button", { name: "已复制" })).toBeInTheDocument();
  });

  it("renders user messages as plain text without markdown parsing", () => {
    render(<MessageBubble message={{ id: "u1", role: "user", content: "**not bold**" }} />);

    expect(screen.getByText("**not bold**")).toBeInTheDocument();
    expect(document.querySelector(".md-content")).toBeNull();
  });

  it("shows the branch button only when onBranch and a persisted seq are present", () => {
    const onBranch = vi.fn();
    const { rerender } = render(
      <MessageBubble message={assistantMessage("回复")} onBranch={onBranch} />,
    );
    expect(screen.queryByRole("button", { name: "从此处分支" })).toBeNull();

    rerender(
      <MessageBubble message={assistantMessage("回复", { seq: 4, branchable: true })} onBranch={onBranch} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "从此处分支" }));
    expect(onBranch).toHaveBeenCalledWith(4);

    rerender(
      <MessageBubble message={assistantMessage("回复", { seq: 4, branchable: false })} onBranch={onBranch} />,
    );
    expect(screen.queryByRole("button", { name: "从此处分支" })).toBeNull();
  });

  it("disables the branch button and shows the busy label while branching", () => {
    render(
      <MessageBubble
        message={assistantMessage("回复", { seq: 4 })}
        onBranch={vi.fn()}
        branching
      />,
    );

    expect(screen.getByRole("button", { name: "正在创建分支" })).toBeDisabled();
  });

  it("renders the regenerate action only when onRegenerate is provided", () => {
    const onRegenerate = vi.fn();
    const { rerender } = render(<MessageBubble message={assistantMessage("回复")} />);
    expect(screen.queryByRole("button", { name: "重新生成" })).toBeNull();

    rerender(<MessageBubble message={assistantMessage("回复")} onRegenerate={onRegenerate} />);
    fireEvent.click(screen.getByRole("button", { name: "重新生成" }));
    expect(onRegenerate).toHaveBeenCalledTimes(1);
  });
});
