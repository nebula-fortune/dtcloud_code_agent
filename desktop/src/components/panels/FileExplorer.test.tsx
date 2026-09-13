import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { FileExplorer } from "./FileExplorer";
import { tauriGetProjectPath, tauriListDirectory, tauriWriteFile } from "../../lib/tauri";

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
    vi.clearAllMocks();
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

  it("refreshes a changed nested directory without collapsing it", async () => {
    let srcReads = 0;
    vi.mocked(tauriListDirectory).mockImplementation(async (path) => {
      if (path === "/workspace") {
        return [{ path: "/workspace/src", name: "src", is_dir: true }];
      }
      srcReads += 1;
      return srcReads === 1
        ? [{ path: "/workspace/src/App.tsx", name: "App.tsx", is_dir: false }]
        : [
            { path: "/workspace/src/App.tsx", name: "App.tsx", is_dir: false },
            { path: "/workspace/src/new.ts", name: "new.ts", is_dir: false },
          ];
    });
    vi.mocked(tauriWriteFile).mockResolvedValue(undefined);
    render(<FileExplorer onFileOpen={vi.fn()} />);
    const src = await screen.findByRole("treeitem", { name: "src" });
    fireEvent.click(src);
    await screen.findByRole("treeitem", { name: /App\.tsx/ });

    fireEvent.contextMenu(src);
    fireEvent.click(screen.getByRole("menuitem", { name: "explorer.newFile" }));
    // TextInputDialog 是懒加载分块，首个渲染帧为 Suspense 兜底，用 findBy 等待
    fireEvent.change(await screen.findByRole("textbox", { name: "explorer.nameLabel" }), { target: { value: "new.ts" } });
    fireEvent.click(screen.getByRole("button", { name: "common.create" }));

    expect(await screen.findByRole("treeitem", { name: /new\.ts/ })).toBeInTheDocument();
    expect(src).toHaveAttribute("aria-expanded", "true");
    expect(tauriWriteFile).toHaveBeenCalledWith("/workspace/src/new.ts", "");
  });

  it("opens the context menu from the keyboard and restores focus on escape", async () => {
    render(<FileExplorer onFileOpen={vi.fn()} />);
    const src = await screen.findByRole("treeitem", { name: "src" });
    fireEvent.focus(src);

    fireEvent.keyDown(src, { key: "F10", shiftKey: true });

    expect(screen.getByRole("menu", { name: "explorer.contextMenu" })).toBeInTheDocument();
    const menuItems = screen.getAllByRole("menuitem");
    expect(menuItems).toHaveLength(4);
    expect(menuItems[0]).toHaveFocus();

    fireEvent.keyDown(menuItems[0]!, { key: "ArrowUp" });
    expect(menuItems[3]).toHaveFocus();
    fireEvent.keyDown(menuItems[3]!, { key: "Home" });
    expect(menuItems[0]).toHaveFocus();
    fireEvent.keyDown(menuItems[0]!, { key: "ArrowDown" });
    expect(menuItems[1]).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });

    await waitFor(() => {
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
      expect(src).toHaveFocus();
    });

    const openProject = screen.getByRole("button", { name: "explorer.openProject" });
    openProject.focus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(openProject).toHaveFocus();
  });

  it("keeps the context menu inside the viewport", async () => {
    const bounds = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
      width: 200,
      height: 160,
      top: 0,
      right: 200,
      bottom: 160,
      left: 0,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    render(<FileExplorer onFileOpen={vi.fn()} />);
    const src = await screen.findByRole("treeitem", { name: "src" });

    fireEvent.contextMenu(src, { clientX: window.innerWidth - 1, clientY: window.innerHeight - 1 });

    // 视口 clamp 在 shared Menu（边距 VIEWPORT_EDGE_PX=8）
    await waitFor(() => {
      expect(screen.getByRole("menu")).toHaveStyle({
        left: `${window.innerWidth - 208}px`,
        top: `${window.innerHeight - 168}px`,
      });
    });
    bounds.mockRestore();
  });
});
