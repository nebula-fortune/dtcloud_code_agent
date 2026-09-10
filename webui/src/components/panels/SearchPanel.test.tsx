import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { searchProjectContent } from "../../lib/panelApi";
import { SearchPanel } from "./SearchPanel";
import type { SearchResult } from "@dtcloud/shared-ui/types/search";

vi.mock("../../lib/panelApi", () => ({ searchProjectContent: vi.fn() }));
const search = vi.mocked(searchProjectContent);

function hit(file: string, line: number, text: string): SearchResult {
  return { file, line, column: 1, text, before: "", after: "" };
}

describe("SearchPanel", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
    vi.restoreAllMocks();
  });

  it("debounces searches, groups hits by file and copies the location", async () => {
    vi.useFakeTimers();
    search.mockResolvedValue([
      hit("src/App.tsx", 10, "const App = 1"),
      hit("src/App.tsx", 20, "export { App }"),
      hit("src/main.tsx", 3, "render(<App />)"),
    ]);
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    const onInsertContext = vi.fn();
    render(<SearchPanel onInsertContext={onInsertContext} />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "App" } });
    expect(search).not.toHaveBeenCalled();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(search).toHaveBeenCalledWith("App", { caseSensitive: false, regexMode: false }, expect.any(AbortSignal));

    // 行级结果按文件分组展示（fake timers 下用同步查询，findBy 的轮询会挂起）
    const firstHit = screen.getByRole("button", { name: "src/App.tsx:10" });
    expect(screen.getByRole("button", { name: "src/App.tsx:20" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "src/main.tsx:3" })).toBeInTheDocument();
    // 命中片段高亮（mark）
    expect(document.querySelector("mark")?.textContent).toBe("App");

    fireEvent.click(firstHit);
    // webui 无编辑器：点击复制 file:line 定位并插入文件上下文
    //（fake timers 下用微任务冲刷代替 waitFor）
    await act(async () => { await Promise.resolve(); });
    expect(writeText).toHaveBeenCalledWith("src/App.tsx:10");
    expect(onInsertContext).toHaveBeenCalledWith("src/App.tsx");
  });

  it("distinguishes request failures from empty results", async () => {
    vi.useFakeTimers();
    search.mockRejectedValue(new Error("offline"));
    render(<SearchPanel />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "missing" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByRole("alert")).toHaveTextContent("offline");
    expect(screen.queryByText("未找到匹配内容")).not.toBeInTheDocument();
  });

  it("shows an inline notice when a search completes with no hits", async () => {
    vi.useFakeTimers();
    search.mockResolvedValue([]);
    render(<SearchPanel />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "nothing" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByText("未找到匹配内容")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("forwards case sensitivity and regex mode to the API", async () => {
    vi.useFakeTimers();
    search.mockResolvedValue([]);
    render(<SearchPanel />);

    fireEvent.click(screen.getByRole("button", { name: "区分大小写" }));
    fireEvent.click(screen.getByRole("button", { name: "使用正则表达式" }));
    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "Foo\\d" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(search).toHaveBeenCalledWith("Foo\\d", { caseSensitive: true, regexMode: true }, expect.any(AbortSignal));
  });
});
