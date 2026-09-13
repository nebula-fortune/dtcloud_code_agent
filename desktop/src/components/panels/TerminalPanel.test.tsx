import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalPanel } from "./TerminalPanel";
import {
  tauriTerminalCreate, tauriTerminalKill, tauriTerminalWrite, onTerminalOutput,
} from "../../lib/tauri";
import { ToastContext } from "../common/useToast";

// jsdom 没有 ResizeObserver（TerminalPanel 的自适应 refit 依赖它）
class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}
vi.stubGlobal("ResizeObserver", ResizeObserverStub);

// xterm 在 jsdom 中无法真实渲染（依赖 canvas/尺寸测量），mock 掉 DOM 交互面
vi.mock("@xterm/xterm", () => ({
  Terminal: vi.fn(() => ({
    loadAddon: vi.fn(),
    open: vi.fn(),
    writeln: vi.fn(),
    write: vi.fn(),
    onData: vi.fn(),
    dispose: vi.fn(),
  })),
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: vi.fn(() => ({ fit: vi.fn() })),
}));
vi.mock("../../lib/tauri", () => ({
  tauriTerminalCreate: vi.fn(),
  tauriTerminalWrite: vi.fn(),
  tauriTerminalKill: vi.fn(),
  onTerminalOutput: vi.fn(),
}));

function renderPanel() {
  const toast = vi.fn();
  const view = render(
    <ToastContext.Provider value={{ toast }}>
      <TerminalPanel />
    </ToastContext.Provider>,
  );
  return { toast, ...view };
}

describe("TerminalPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(onTerminalOutput).mockResolvedValue(vi.fn());
    vi.mocked(tauriTerminalWrite).mockResolvedValue(undefined);
    vi.mocked(tauriTerminalKill).mockResolvedValue(undefined);
  });

  it("spawns one PTY on mount and shows its tab", async () => {
    vi.mocked(tauriTerminalCreate).mockResolvedValue(7);

    renderPanel();

    await waitFor(() => expect(tauriTerminalCreate).toHaveBeenCalledOnce());
    expect(await screen.findByText("terminal.tabLabel")).toBeInTheDocument();
    expect(onTerminalOutput).toHaveBeenCalledOnce();
  });

  it("creates another terminal from + and switches active tab", async () => {
    vi.mocked(tauriTerminalCreate)
      .mockResolvedValueOnce(1)
      .mockResolvedValueOnce(2);

    renderPanel();
    await screen.findAllByText("terminal.tabLabel");

    fireEvent.click(screen.getByRole("button", { name: "terminal.newTerminal" }));
    await waitFor(() => expect(tauriTerminalCreate).toHaveBeenCalledTimes(2));
    expect(await screen.findAllByText("terminal.tabLabel")).toHaveLength(2);
  });

  it("activates a tab with Enter (div-based tabs need explicit activation)", async () => {
    vi.mocked(tauriTerminalCreate)
      .mockResolvedValueOnce(1)
      .mockResolvedValueOnce(2);

    renderPanel();
    await waitFor(() => expect(tauriTerminalCreate).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByRole("button", { name: "terminal.newTerminal" }));
    await waitFor(() => expect(screen.getAllByText("terminal.tabLabel")).toHaveLength(2));

    const firstTab = screen.getAllByText("terminal.tabLabel")[0]!;
    fireEvent.keyDown(firstTab, { key: "Enter" });
    await waitFor(() => expect(
      screen.getAllByText("terminal.tabLabel")[0]!.closest('[role="tab"]'),
    ).toHaveAttribute("aria-selected", "true"));
  });

  it("kills only the closed terminal and falls back to the last remaining tab", async () => {
    vi.mocked(tauriTerminalCreate)
      .mockResolvedValueOnce(1)
      .mockResolvedValueOnce(2);

    renderPanel();
    fireEvent.click(screen.getByRole("button", { name: "terminal.newTerminal" }));
    await waitFor(() => expect(tauriTerminalCreate).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getAllByText("terminal.tabLabel")).toHaveLength(2));

    const closeButtons = screen.getAllByRole("button", { name: "terminal.close" });
    fireEvent.click(closeButtons[1]!);

    await waitFor(() => expect(tauriTerminalKill).toHaveBeenCalledWith(2));
    expect(tauriTerminalKill).not.toHaveBeenCalledWith(1);
    expect(screen.getAllByText("terminal.tabLabel")).toHaveLength(1);
  });

  it("kills all PTYs on unmount", async () => {
    vi.mocked(tauriTerminalCreate)
      .mockResolvedValueOnce(1)
      .mockResolvedValueOnce(2);

    const { unmount } = renderPanel();
    fireEvent.click(screen.getByRole("button", { name: "terminal.newTerminal" }));
    await waitFor(() => expect(tauriTerminalCreate).toHaveBeenCalledTimes(2));

    unmount();

    await waitFor(() => {
      expect(tauriTerminalKill).toHaveBeenCalledWith(1);
      expect(tauriTerminalKill).toHaveBeenCalledWith(2);
    });
  });

  it("surfaces a toast when PTY creation fails instead of failing silently", async () => {
    vi.mocked(tauriTerminalCreate).mockRejectedValue(new Error("spawn failed"));

    const { toast } = renderPanel();

    // formatError 优先透传 Error.message；关键回归点是失败不再静默
    await waitFor(() => expect(toast).toHaveBeenCalledOnce());
    expect(toast).toHaveBeenCalledWith("spawn failed", "error");
  });
});
