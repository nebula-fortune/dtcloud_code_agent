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

  it("断线时仍可编辑草稿，只拦截发送", () => {
    const onSend = vi.fn();
    renderInput({ connected: false, onSend });
    const input = screen.getByRole("combobox");

    expect(input).not.toBeDisabled();
    fireEvent.change(input, { target: { value: "离线草稿" } });
    expect(input).toHaveValue("离线草稿");
    expect(screen.getByRole("button", { name: "发送" })).toBeDisabled();

    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSend).not.toHaveBeenCalled();
    expect(input).toHaveValue("离线草稿");
  });

  it("断线时斜杠命令补全也不派发命令", () => {
    const onSend = vi.fn();
    renderInput({ connected: false, onSend });
    const input = screen.getByRole("combobox");

    fireEvent.change(input, { target: { value: "/" } });
    fireEvent.keyDown(input, { key: "Enter" });

    expect(onSend).not.toHaveBeenCalled();
    expect(input).toHaveValue("/");
  });
});

describe("InputArea attachments", () => {
  /** 同步完成读取的 FileReader 替身：data URL 直接用文件名区分内容。 */
  class Reader {
    result: string | null = null;
    onload: null | (() => void) = null;
    onerror: null | (() => void) = null;
    readAsDataURL(file: Blob) {
      this.result = `data:image/png;base64,${(file as File).name}`;
      this.onload?.();
    }
  }

  const image = (name: string) => new File(["pixel"], name, { type: "image/png" });

  afterEach(() => vi.unstubAllGlobals());

  it("accepts a paste of screenshot images and joins them on send", async () => {
    vi.stubGlobal("FileReader", Reader);
    const onSend = vi.fn();
    renderInput({ onSend });
    const input = screen.getByRole("combobox");
    const item = (name: string) => ({
      kind: "file",
      type: "image/png",
      getAsFile: () => image(name),
    });

    fireEvent.paste(input, { clipboardData: { items: [item("shot-a.png"), item("shot-b.png")] } });
    await waitFor(() => expect(screen.getByText("shot-b.png")).toBeInTheDocument());
    expect(screen.getAllByTitle("移除附件")).toHaveLength(2);
    const thumbs = document.querySelectorAll("img.attachment-thumb");
    expect(thumbs).toHaveLength(2);
    expect(thumbs[0]).toHaveAttribute("src", "data:image/png;base64,shot-a.png");

    fireEvent.change(input, { target: { value: "对比这两张截图" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    expect(onSend).toHaveBeenCalledWith(
      "data:image/png;base64,shot-a.png\n\ndata:image/png;base64,shot-b.png\n\n对比这两张截图",
    );
  });

  it("ignores text-only paste so the native paste is not blocked", () => {
    vi.stubGlobal("FileReader", Reader);
    renderInput();
    const input = screen.getByRole("combobox");

    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.assign(event, { clipboardData: { items: [{ kind: "string", type: "text/plain" }] } });
    input.dispatchEvent(event);

    expect(event.defaultPrevented).toBe(false);
  });

  it("accepts multiple picked images and removes them individually", async () => {
    vi.stubGlobal("FileReader", Reader);
    renderInput();
    const fileInput = document.querySelector('input[type="file"]') as HTMLInputElement;
    expect(fileInput).toHaveAttribute("multiple");

    fireEvent.change(fileInput, { target: { files: [image("one.png"), image("two.png")] } });
    await waitFor(() => expect(screen.getByText("two.png")).toBeInTheDocument());
    expect(screen.getAllByTitle("移除附件")).toHaveLength(2);

    fireEvent.click(screen.getAllByTitle("移除附件")[0]!);

    expect(screen.queryByText("one.png")).not.toBeInTheDocument();
    expect(screen.getByText("two.png")).toBeInTheDocument();
  });

  it("announces the attachment count for screen readers", async () => {
    vi.stubGlobal("FileReader", Reader);
    renderInput();
    const fileInput = document.querySelector('input[type="file"]') as HTMLInputElement;

    fireEvent.change(fileInput, { target: { files: [image("a11y.png")] } });
    await waitFor(() => expect(screen.getByText("已附加 1 张图片")).toBeInTheDocument());

    fireEvent.change(fileInput, { target: { files: [image("second.png")] } });
    await waitFor(() => expect(screen.getByText("已附加 2 张图片")).toBeInTheDocument());
  });

  it("caps one message at four images and reports the limit", async () => {
    vi.stubGlobal("FileReader", Reader);
    renderInput();
    const fileInput = document.querySelector('input[type="file"]') as HTMLInputElement;

    fireEvent.change(fileInput, {
      target: { files: [image("1.png"), image("2.png"), image("3.png"), image("4.png"), image("5.png")] },
    });

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("单条消息最多附加 4 张图片。"));
    expect(screen.getAllByTitle("移除附件")).toHaveLength(4);
  });
});

describe("InputArea next-step suggestion", () => {
  it("shows the suggestion as the placeholder when the input is empty", () => {
    renderInput({ suggestion: "运行测试，验证以上修改" });

    const input = screen.getByRole("combobox");
    expect(input).toHaveAttribute(
      "placeholder",
      "运行测试，验证以上修改  ⇥Tab 填入",
    );
  });

  it("Tab fills the suggestion into the input and consumes it", () => {
    const onSuggestionConsumed = vi.fn();
    const { container } = renderInput({
      suggestion: "运行测试，验证以上修改",
      onSuggestionConsumed,
    });
    const input = container.querySelector("textarea")!;

    fireEvent.keyDown(input, { key: "Tab" });

    expect(input).toHaveValue("运行测试，验证以上修改");
    expect(onSuggestionConsumed).toHaveBeenCalled();
  });

  it("typing dismisses the suggestion via onSuggestionConsumed", () => {
    const onSuggestionConsumed = vi.fn();
    const { container } = renderInput({
      suggestion: "运行测试，验证以上修改",
      onSuggestionConsumed,
    });
    const input = container.querySelector("textarea")!;

    fireEvent.change(input, { target: { value: "自" } });

    expect(onSuggestionConsumed).toHaveBeenCalled();
    expect(input).toHaveValue("自");
  });

  it("keeps the plain placeholder when no suggestion is present", () => {
    renderInput();

    const input = screen.getByRole("combobox");
    expect(input.getAttribute("placeholder")).toContain("输入消息");
    expect(input.getAttribute("placeholder")).not.toContain("⇥Tab 填入");
  });
});
