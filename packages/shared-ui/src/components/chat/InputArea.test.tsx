import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { InputArea, type InputAreaProps } from "./InputArea";
import { slashCommandsFor } from "../../lib/slashCommands";

const COMMANDS = slashCommandsFor("web");

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function renderInput(props: Partial<InputAreaProps> = {}) {
  return render(
    <InputArea
      onSend={vi.fn()}
      onStop={vi.fn()}
      streaming={false}
      commands={COMMANDS}
      searchFiles={vi.fn().mockResolvedValue([])}
      {...props}
    />,
  );
}

describe("InputArea suggestion listbox semantics", () => {
  it("exposes collapsed combobox state by default", () => {
    renderInput();

    const input = screen.getByRole("combobox");
    expect(input).toHaveAttribute("aria-expanded", "false");
    expect(input).toHaveAttribute("aria-autocomplete", "list");
    expect(input).not.toHaveAttribute("aria-controls");
    expect(input).not.toHaveAttribute("aria-activedescendant");
  });

  it("links the slash-command listbox and follows keyboard selection", () => {
    renderInput();
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "/" } });

    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(input).toHaveAttribute("aria-controls", "chat-command-listbox");
    expect(input).toHaveAttribute("aria-activedescendant", "chat-command-option-0");
    expect(screen.getByRole("listbox", { name: "可用斜杠命令" })).toHaveAttribute(
      "id",
      "chat-command-listbox",
    );
    expect(document.getElementById("chat-command-option-0")).toHaveAttribute("aria-selected", "true");

    fireEvent.keyDown(input, { key: "ArrowDown" });

    expect(input).toHaveAttribute("aria-activedescendant", "chat-command-option-1");
    expect(document.getElementById("chat-command-option-1")).toHaveAttribute("aria-selected", "true");
  });

  it("links the file-reference listbox while an @ reference is active", async () => {
    const searchFiles = vi.fn().mockResolvedValue(["src/App.tsx", "src/App.test.tsx"]);
    renderInput({ searchFiles });
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "@App" } });

    // 防抖窗口后列表出现（waitFor 轮询会跨过 150ms 定时器）
    await waitFor(() => {
      expect(screen.getByRole("listbox", { name: "可引用文件" })).toBeInTheDocument();
      expect(document.getElementById("chat-file-option-0")).toBeInTheDocument();
    }, { timeout: 2000 });
    expect(input).toHaveAttribute("aria-controls", "chat-file-listbox");
    expect(input).toHaveAttribute("aria-activedescendant", "chat-file-option-0");

    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input).toHaveAttribute("aria-activedescendant", "chat-file-option-1");
  });

  it("连打字符只发一次搜索（150ms 防抖），且搜索中保持展开与 status 提示", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const searchFiles = vi.fn().mockResolvedValue(["src/App.tsx"]);
    renderInput({ searchFiles });
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "@" } });
    fireEvent.change(input, { target: { value: "@A" } });
    fireEvent.change(input, { target: { value: "@Ap" } });
    fireEvent.change(input, { target: { value: "@App" } });

    // 连打期间：请求尚未发出（防抖窗口内），但 combobox 已展开（搜索中语义）
    expect(searchFiles).not.toHaveBeenCalled();
    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("status")).toHaveTextContent("正在搜索文件");

    // shouldAdvanceTime 让真实计时器推进（waitFor 可用），advanceTimersByTime 精确触发防抖到期
    await act(async () => {
      vi.advanceTimersByTime(150);
    });

    // 停顿后只发一次，且用的是最后一个 query
    expect(searchFiles).toHaveBeenCalledTimes(1);
    expect(searchFiles).toHaveBeenCalledWith("App", expect.any(AbortSignal));
    await waitFor(() => {
      expect(screen.getByText("src/App.tsx")).toBeInTheDocument();
    }, { timeout: 2000 });
  });

  it("query 清空回到最近引用（不搜后端、无搜索态）", async () => {
    const searchFiles = vi.fn().mockResolvedValue([]);
    renderInput({ searchFiles });
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "@App" } });
    await waitFor(() => {
      expect(searchFiles).toHaveBeenCalledTimes(1);
    }, { timeout: 2000 });

    fireEvent.change(input, { target: { value: "@" } });
    await waitFor(() => {
      expect(input).toHaveAttribute("aria-expanded", "false");
    }, { timeout: 2000 });
    expect(searchFiles).toHaveBeenCalledTimes(1);
  });
});
