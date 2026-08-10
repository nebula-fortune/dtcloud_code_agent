import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SearchPanel } from "./SearchPanel";
import { tauriGetProjectPath, tauriGlobalSearch } from "../../lib/tauri";

vi.mock("../../lib/tauri", () => ({
  tauriGetProjectPath: vi.fn(),
  tauriGlobalSearch: vi.fn(),
}));

describe("SearchPanel file navigation", () => {
  beforeEach(() => {
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/workspace");
    vi.mocked(tauriGlobalSearch).mockResolvedValue([{
      file: "src/main.ts",
      line: 12,
      column: 4,
      text: "const target = true;",
      before: "",
      after: "",
    }]);
  });

  it("opens a search result using the project root", async () => {
    const onFileOpen = vi.fn();
    render(<SearchPanel onFileOpen={onFileOpen} />);

    fireEvent.change(screen.getByPlaceholderText("search.placeholder"), { target: { value: "target" } });
    await waitFor(() => expect(screen.getByText("src/main.ts:12")).toBeInTheDocument(), { timeout: 1000 });
    fireEvent.click(screen.getByRole("button", { name: /src\/main\.ts:12/ }));

    expect(onFileOpen).toHaveBeenCalledWith("/workspace/src/main.ts", 12, 4);
  });

  it("shows search failures inline instead of looking like an empty result", async () => {
    vi.mocked(tauriGlobalSearch).mockRejectedValue(new Error("正则表达式无效"));
    render(<SearchPanel />);

    fireEvent.change(screen.getByPlaceholderText("search.placeholder"), { target: { value: "[" } });

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("正则表达式无效"), { timeout: 1000 });
    expect(screen.queryByText("search.noResults")).not.toBeInTheDocument();
  });

  it("does not show an empty state while search is pending", async () => {
    vi.mocked(tauriGlobalSearch).mockResolvedValue([]);
    render(<SearchPanel />);

    fireEvent.change(screen.getByPlaceholderText("search.placeholder"), { target: { value: "missing" } });
    expect(screen.queryByText("search.noResults")).not.toBeInTheDocument();

    await waitFor(() => {
      expect(screen.getByText("search.noResults")).toBeInTheDocument();
    }, { timeout: 1000 });
  });

  it("exposes search mode toggle states", () => {
    vi.mocked(tauriGetProjectPath).mockReturnValue(new Promise(() => {}));
    render(<SearchPanel />);
    const matchCase = screen.getByRole("button", { name: "search.matchCase" });
    const useRegex = screen.getByRole("button", { name: "search.useRegex" });

    expect(matchCase).toHaveAttribute("aria-pressed", "false");
    expect(useRegex).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(matchCase);
    fireEvent.click(useRegex);
    expect(matchCase).toHaveAttribute("aria-pressed", "true");
    expect(useRegex).toHaveAttribute("aria-pressed", "true");
  });

  it("navigates results with a single tab stop", async () => {
    vi.mocked(tauriGlobalSearch).mockResolvedValue([
      { file: "src/first.ts", line: 1, column: 1, text: "target one", before: "", after: "" },
      { file: "src/second.ts", line: 2, column: 3, text: "target two", before: "", after: "" },
    ]);
    const onFileOpen = vi.fn();
    render(<SearchPanel onFileOpen={onFileOpen} />);

    fireEvent.change(screen.getByPlaceholderText("search.placeholder"), { target: { value: "target" } });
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
    const input = screen.getByPlaceholderText("search.placeholder");

    fireEvent.change(input, { target: { value: "pending" } });
    const clear = screen.getByRole("button", { name: "search.clear" });
    fireEvent.click(clear);

    expect(input).toHaveValue("");
    expect(input).toHaveFocus();
    expect(screen.queryByText("search.noResults")).not.toBeInTheDocument();
    await waitFor(() => expect(tauriGetProjectPath).toHaveBeenCalled());
  });

  it("removes stale results when a new search starts", async () => {
    vi.mocked(tauriGlobalSearch)
      .mockResolvedValueOnce([{
        file: "src/old.ts",
        line: 4,
        column: 2,
        text: "old target",
        before: "",
        after: "",
      }])
      .mockReturnValueOnce(new Promise(() => {}));
    render(<SearchPanel onFileOpen={vi.fn()} />);
    const input = screen.getByPlaceholderText("search.placeholder");

    fireEvent.change(input, { target: { value: "old" } });
    expect(await screen.findByRole("button", { name: /src\/old\.ts:4/ }, { timeout: 1000 })).toBeInTheDocument();

    fireEvent.change(input, { target: { value: "new" } });
    expect(screen.queryByRole("button", { name: /src\/old\.ts:4/ })).not.toBeInTheDocument();
    expect(screen.queryByText("search.noResults")).not.toBeInTheDocument();
  });
});
