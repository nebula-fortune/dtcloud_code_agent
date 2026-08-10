import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CommandPalette } from "./CommandPalette";
import { tauriGetProjectPath, tauriSearchFiles } from "../../lib/tauri";

vi.mock("../../lib/tauri", () => ({
  tauriGetProjectPath: vi.fn(),
  tauriSearchFiles: vi.fn(),
}));

describe("CommandPalette file search", () => {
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
});
