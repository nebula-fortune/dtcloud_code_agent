import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SearchResult } from "../../types/search";
import { SearchPanel, type SearchTransport } from "./SearchPanel";

function hit(file: string, line: number, text: string): SearchResult {
  return { file, line, column: 1, text, before: "", after: "" };
}

function makeTransport(results: SearchResult[] | Error): SearchTransport {
  return {
    search: vi.fn().mockImplementation(() =>
      results instanceof Error ? Promise.reject(results) : Promise.resolve(results),
    ),
  };
}

describe("SearchPanel", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
    vi.restoreAllMocks();
  });

  it("debounces searches, groups hits by file and copies the location", async () => {
    vi.useFakeTimers();
    const transport = makeTransport([
      hit("src/App.tsx", 10, "const App = 1"),
      hit("src/App.tsx", 20, "export { App }"),
      hit("src/main.tsx", 3, "render(<App />)"),
    ]);
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    const onInsertContext = vi.fn();
    render(<SearchPanel transport={transport} onInsertContext={onInsertContext} />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "App" } });
    expect(transport.search).not.toHaveBeenCalled();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(transport.search).toHaveBeenCalledWith("App", { caseSensitive: false, regexMode: false }, expect.any(AbortSignal));

    // 行级结果按文件分组展示（fake timers 下用同步查询，findBy 的轮询会挂起）
    const firstHit = screen.getByRole("button", { name: "src/App.tsx:10" });
    expect(screen.getByRole("button", { name: "src/App.tsx:20" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "src/main.tsx:3" })).toBeInTheDocument();
    // 命中片段高亮（mark）
    expect(document.querySelector("mark")?.textContent).toBe("App");

    fireEvent.click(firstHit);
    // 点击复制 file:line 定位并回调文件上下文（fake timers 下用微任务冲刷代替 waitFor）
    await act(async () => { await Promise.resolve(); });
    expect(writeText).toHaveBeenCalledWith("src/App.tsx:10");
    expect(onInsertContext).toHaveBeenCalledWith("src/App.tsx");
  });

  it("distinguishes request failures from empty results", async () => {
    vi.useFakeTimers();
    render(<SearchPanel transport={makeTransport(new Error("offline"))} />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "missing" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByRole("alert")).toHaveTextContent("offline");
    expect(screen.queryByText("未找到匹配内容")).not.toBeInTheDocument();
  });

  it("shows an inline notice when a search completes with no hits", async () => {
    vi.useFakeTimers();
    render(<SearchPanel transport={makeTransport([])} />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "nothing" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByText("未找到匹配内容")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("forwards case sensitivity and regex mode to the transport", async () => {
    vi.useFakeTimers();
    const transport = makeTransport([]);
    render(<SearchPanel transport={transport} />);

    fireEvent.click(screen.getByRole("button", { name: "区分大小写" }));
    fireEvent.click(screen.getByRole("button", { name: "使用正则表达式" }));
    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "Foo\\d" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(transport.search).toHaveBeenCalledWith("Foo\\d", { caseSensitive: true, regexMode: true }, expect.any(AbortSignal));
  });

  it("caps rendered results at limit and shows the truncation hint", async () => {
    vi.useFakeTimers();
    const results = Array.from({ length: 5 }, (_, i) => hit("src/a.ts", i + 1, `match ${i}`));
    render(<SearchPanel transport={makeTransport(results)} limit={3} />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "match" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByText(/5 个结果/)).toHaveTextContent("（显示前 3 条）");
    expect(screen.getByRole("button", { name: "src/a.ts:3" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "src/a.ts:4" })).not.toBeInTheDocument();
  });

  it("calls onOpenResult with the full result instead of copying when provided", async () => {
    vi.useFakeTimers();
    const results = [hit("src/App.tsx", 10, "const App = 1")];
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    const onOpenResult = vi.fn();
    const onInsertContext = vi.fn();
    render(
      <SearchPanel
        transport={makeTransport(results)}
        onOpenResult={onOpenResult}
        onInsertContext={onInsertContext}
      />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "App" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });

    fireEvent.click(screen.getByRole("button", { name: "src/App.tsx:10" }));
    expect(onOpenResult).toHaveBeenCalledWith(results[0]);
    // onOpenResult 接管后不复制、不回调 onInsertContext
    expect(writeText).not.toHaveBeenCalled();
    expect(onInsertContext).not.toHaveBeenCalled();

    // 键盘 Enter 同样走 onOpenResult
    fireEvent.keyDown(screen.getByRole("button", { name: "src/App.tsx:10" }), { key: "Enter" });
    expect(onOpenResult).toHaveBeenCalledTimes(2);
  });

  it("renders a clear button only when enabled and query is non-empty; clearing resets the panel", async () => {
    vi.useFakeTimers();
    const transport = makeTransport([hit("src/a.ts", 1, "match")]);
    render(<SearchPanel transport={transport} showClearButton />);

    const input = screen.getByRole("textbox", { name: "搜索项目文件内容" });
    // 无输入时不显示清空按钮
    expect(screen.queryByRole("button", { name: "清空搜索" })).not.toBeInTheDocument();

    fireEvent.change(input, { target: { value: "match" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByRole("button", { name: "src/a.ts:1" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "清空搜索" }));
    expect(input).toHaveValue("");
    expect(screen.queryByRole("button", { name: "src/a.ts:1" })).not.toBeInTheDocument();
    expect(screen.getByText("输入关键词搜索文件内容")).toBeInTheDocument();
    expect(document.activeElement).toBe(input);
  });

  it("does not render the clear button by default", () => {
    render(<SearchPanel transport={makeTransport([])} />);
    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "x" } });
    expect(screen.queryByRole("button", { name: "清空搜索" })).not.toBeInTheDocument();
  });

  it("stays in loading state during the debounce window (no empty-result flash)", async () => {
    vi.useFakeTimers();
    // 上一次搜索返回空结果后继续键入：防抖窗口内不得闪"未找到匹配内容"
    const transport = makeTransport([]);
    render(<SearchPanel transport={transport} />);
    const input = screen.getByRole("textbox", { name: "搜索项目文件内容" });

    fireEvent.change(input, { target: { value: "first" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByText("未找到匹配内容")).toBeInTheDocument();

    fireEvent.change(input, { target: { value: "first q" } });
    // 未推进防抖计时器：仍处 loading，空结果提示与空输入提示都不出现
    expect(screen.queryByText("未找到匹配内容")).not.toBeInTheDocument();
    expect(screen.queryByText("输入关键词搜索文件内容")).not.toBeInTheDocument();
  });
});
