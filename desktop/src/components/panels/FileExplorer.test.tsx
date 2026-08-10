import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { FileExplorer } from "./FileExplorer";
import { tauriGetProjectPath, tauriListDirectory } from "../../lib/tauri";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

vi.mock("../../lib/tauri", () => ({
  tauriListDirectory: vi.fn(),
  tauriReadFile: vi.fn(),
  tauriWriteFile: vi.fn(),
  tauriDeleteFile: vi.fn(),
  tauriRenameFile: vi.fn(),
  tauriGetProjectPath: vi.fn(),
  tauriSetProjectPath: vi.fn(),
}));

describe("FileExplorer keyboard focus", () => {
  beforeEach(() => {
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/workspace");
    vi.mocked(tauriListDirectory).mockResolvedValue([
      { path: "/workspace/src", name: "src", is_dir: true },
      { path: "/workspace/README.md", name: "README.md", is_dir: false },
    ]);
  });

  it("keeps a single tree item in the tab order", async () => {
    render(<FileExplorer onFileOpen={vi.fn()} />);
    const items = await screen.findAllByRole("treeitem");

    await waitFor(() => {
      expect(items.filter((item) => item.tabIndex === 0)).toHaveLength(1);
    });

    const secondItem = items[1];
    expect(secondItem).toBeDefined();
    fireEvent.focus(secondItem!);

    await waitFor(() => {
      expect(items[0]).toHaveAttribute("tabindex", "-1");
      expect(secondItem).toHaveAttribute("tabindex", "0");
    });
  });
});
