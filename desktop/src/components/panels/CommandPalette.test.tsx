import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CommandPalette } from "./CommandPalette";
import { tauriGetProjectPath, tauriSearchFiles } from "../../lib/tauri";

vi.mock("../../lib/tauri", () => ({
  tauriGetProjectPath: vi.fn(),
  tauriSearchFiles: vi.fn(),
}));

describe("CommandPalette interaction", () => {
  it("distinguishes search failures from empty results", async () => {
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/workspace");
    vi.mocked(tauriSearchFiles).mockRejectedValue(new Error("search unavailable"));

    render(
      <CommandPalette
        open
        mode="file"
        onClose={vi.fn()}
        onFileSelect={vi.fn()}
      />,
    );

    expect(await screen.findByRole("alert")).toHaveTextContent("commandPalette.searchFailed");
    expect(screen.queryByText("commandPalette.noMatch")).not.toBeInTheDocument();
  });

  it("keeps the keyboard-selected command visible", () => {
    const scrollIntoView = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value: scrollIntoView,
    });

    render(
      <CommandPalette
        open
        mode="command"
        onClose={vi.fn()}
        onFileSelect={vi.fn()}
      />,
    );
    scrollIntoView.mockClear();

    fireEvent.keyDown(screen.getByRole("combobox"), { key: "ArrowDown" });

    expect(screen.getAllByRole("option")[1]).toHaveAttribute("aria-selected", "true");
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
  });

  it("presents file names separately from their paths", async () => {
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/workspace");
    vi.mocked(tauriSearchFiles).mockResolvedValue([
      { name: "App.tsx", path: "/workspace/desktop/src/App.tsx", is_dir: false },
    ]);

    render(
      <CommandPalette
        open
        mode="file"
        onClose={vi.fn()}
        onFileSelect={vi.fn()}
      />,
    );

    await waitFor(() => expect(screen.getByRole("option")).toHaveTextContent("App.tsx"));
    expect(screen.getByRole("option")).toHaveTextContent("/workspace/desktop/src");
  });
});
