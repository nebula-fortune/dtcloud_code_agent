import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SearchPanel } from "./SearchPanel";
import { tauriGetProjectPath, tauriGlobalSearch } from "../../lib/tauri";
import type { SearchResult } from "../../types";

vi.mock("../../lib/tauri", () => ({
  tauriGetProjectPath: vi.fn(),
  tauriGlobalSearch: vi.fn(),
}));

const makeResult = (file: string, line: number, column: number): SearchResult => ({
  file,
  line,
  column,
  text: `const target = true; // ${file}`,
  before: "",
  after: "",
});

beforeEach(() => {
  // mock 调用历史跨用例累积（实现由各用例自行 mockResolvedValue），
  // 凡断言调用次数的用例都依赖先清零。
  vi.clearAllMocks();
});

describe("SearchPanel shell (rootPath gate)", () => {
  it("does not mount the shared panel while the project root is resolving", () => {
    vi.mocked(tauriGetProjectPath).mockReturnValue(new Promise(() => {}));
    render(<SearchPanel />);
    expect(screen.queryByPlaceholderText("sidebarPanel.searchPlaceholder")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows the root failure hint instead of the shared panel", async () => {
    vi.mocked(tauriGetProjectPath).mockRejectedValue(new Error("no cwd"));
    render(<SearchPanel />);
    expect(await screen.findByRole("alert")).toHaveTextContent("search.rootFailed");
    expect(screen.queryByPlaceholderText("sidebarPanel.searchPlaceholder")).not.toBeInTheDocument();
  });

  it("treats an empty project root as unavailable", async () => {
    vi.mocked(tauriGetProjectPath).mockResolvedValue("");
    render(<SearchPanel />);
    expect(await screen.findByRole("alert")).toHaveTextContent("search.rootFailed");
  });
});

describe("SearchPanel file navigation", () => {
  beforeEach(() => {
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/workspace");
    vi.mocked(tauriGlobalSearch).mockResolvedValue([makeResult("src/main.ts", 12, 4)]);
  });

  it("opens a search result using the project root", async () => {
    const onFileOpen = vi.fn();
    render(<SearchPanel onFileOpen={onFileOpen} />);

    fireEvent.change(await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder"), { target: { value: "target" } });
    fireEvent.click(await screen.findByRole("button", { name: "src/main.ts:12" }, { timeout: 1000 }));

    expect(onFileOpen).toHaveBeenCalledWith("/workspace/src/main.ts", 12, 4);
  });

  it("forwards case/regex options to the Tauri transport", async () => {
    render(<SearchPanel />);
    const input = await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder");
    fireEvent.click(screen.getByRole("button", { name: "sidebarPanel.searchCase" }));
    fireEvent.click(screen.getByRole("button", { name: "sidebarPanel.searchRegex" }));
    fireEvent.change(input, { target: { value: "target" } });

    await waitFor(() => expect(tauriGlobalSearch).toHaveBeenCalledWith("/workspace", "target", true, true), { timeout: 1000 });
  });

  it("shows search failures inline instead of looking like an empty result", async () => {
    vi.mocked(tauriGlobalSearch).mockRejectedValue(new Error("正则表达式无效"));
    render(<SearchPanel />);

    fireEvent.change(await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder"), { target: { value: "[" } });

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("正则表达式无效"), { timeout: 1000 });
    expect(screen.queryByText("sidebarPanel.noResults")).not.toBeInTheDocument();
  });

  it("does not show an empty state while search is pending", async () => {
    // shared 面板在防抖计时器内才置 loading（键入到请求发出的 300ms 窗口属共享实现细节），
    // 这里断言请求发出后的在途状态不展示空结果。
    vi.mocked(tauriGlobalSearch).mockReturnValue(new Promise(() => {}));
    render(<SearchPanel />);

    fireEvent.change(await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder"), { target: { value: "missing" } });
    await waitFor(() => expect(tauriGlobalSearch).toHaveBeenCalled(), { timeout: 1000 });
    expect(screen.queryByText("sidebarPanel.noResults")).not.toBeInTheDocument();
  });

  it("shows the empty state after an empty result resolves", async () => {
    vi.mocked(tauriGlobalSearch).mockResolvedValue([]);
    render(<SearchPanel />);

    fireEvent.change(await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder"), { target: { value: "missing" } });
    await waitFor(() => {
      expect(screen.getByText("sidebarPanel.noResults")).toBeInTheDocument();
    }, { timeout: 1000 });
  });

  it("navigates results with a single tab stop", async () => {
    vi.mocked(tauriGlobalSearch).mockResolvedValue([
      makeResult("src/first.ts", 1, 1),
      makeResult("src/second.ts", 2, 3),
    ]);
    const onFileOpen = vi.fn();
    render(<SearchPanel onFileOpen={onFileOpen} />);

    fireEvent.change(await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder"), { target: { value: "target" } });
    const first = await screen.findByRole("button", { name: /src\/first\.ts:1/ }, { timeout: 1000 });
    const second = screen.getByRole("button", { name: /src\/second\.ts:2/ });

    expect(first).toHaveAttribute("tabindex", "0");
    expect(second).toHaveAttribute("tabindex", "-1");
    fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(second).toHaveFocus();
    expect(second).toHaveAttribute("tabindex", "0");

    fireEvent.keyDown(second, { key: "Enter" });
    expect(onFileOpen).toHaveBeenCalledWith("/workspace/src/second.ts", 2, 3);
  });

  it("clears a pending search and keeps input focus", async () => {
    vi.mocked(tauriGlobalSearch).mockReturnValue(new Promise(() => {}));
    render(<SearchPanel />);
    const input = await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder");

    fireEvent.change(input, { target: { value: "pending" } });
    const clear = await screen.findByRole("button", { name: "sidebarPanel.searchClear" });
    fireEvent.click(clear);

    expect(input).toHaveValue("");
    expect(input).toHaveFocus();
    expect(screen.queryByText("sidebarPanel.noResults")).not.toBeInTheDocument();
  });

  it("discards a stale response superseded by a newer search", async () => {
    let resolveStale!: (results: SearchResult[]) => void;
    vi.mocked(tauriGlobalSearch)
      .mockImplementationOnce(() => new Promise((resolve) => { resolveStale = resolve; }))
      .mockResolvedValue([makeResult("src/new.ts", 9, 1)]);
    render(<SearchPanel onFileOpen={vi.fn()} />);
    const input = await screen.findByPlaceholderText("sidebarPanel.searchPlaceholder");

    fireEvent.change(input, { target: { value: "old" } });
    await waitFor(() => expect(tauriGlobalSearch).toHaveBeenCalledTimes(1), { timeout: 1000 });

    fireEvent.change(input, { target: { value: "new" } });
    expect(await screen.findByRole("button", { name: /src\/new\.ts:9/ }, { timeout: 1000 })).toBeInTheDocument();

    // 旧请求晚到：transport 已随防抖 abort 以 AbortError 拒绝，结果不得回写
    await act(async () => { resolveStale([makeResult("src/old.ts", 4, 2)]); });
    expect(screen.queryByRole("button", { name: /src\/old\.ts:4/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /src\/new\.ts:9/ })).toBeInTheDocument();
  });
});
