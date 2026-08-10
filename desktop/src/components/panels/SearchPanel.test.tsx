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

    expect(onFileOpen).toHaveBeenCalledWith("/workspace/src/main.ts");
  });
});
