import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { searchProjectFiles } from "../../lib/sidebarApi";
import { SearchPanel } from "./SearchPanel";

vi.mock("../../lib/sidebarApi", () => ({ searchProjectFiles: vi.fn() }));
const search = vi.mocked(searchProjectFiles);

describe("SearchPanel", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("debounces searches and inserts the selected result", async () => {
    vi.useFakeTimers();
    search.mockResolvedValue(["src/App.tsx"]);
    const onInsertContext = vi.fn();
    render(<SearchPanel onInsertContext={onInsertContext} />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "App" } });
    expect(search).not.toHaveBeenCalled();
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(search).toHaveBeenCalledWith("App", expect.any(AbortSignal));
    fireEvent.click(screen.getByRole("button", { name: "src/App.tsx" }));
    expect(onInsertContext).toHaveBeenCalledWith("src/App.tsx");
  });

  it("distinguishes request failures from empty results", async () => {
    vi.useFakeTimers();
    search.mockRejectedValue(new Error("offline"));
    render(<SearchPanel />);

    fireEvent.change(screen.getByRole("textbox", { name: "搜索项目文件内容" }), { target: { value: "missing" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(300); });
    expect(screen.getByRole("alert")).toHaveTextContent("搜索失败，请稍后重试");
    expect(screen.queryByText("未找到匹配文件")).not.toBeInTheDocument();
  });
});
