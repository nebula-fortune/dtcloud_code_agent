import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ShortcutsDialogShell } from "./ShortcutsDialogShell";
import { ToastViewport } from "./Toast";

describe("ShortcutsDialogShell", () => {
  const rows = [
    { id: "commands.newSession", label: "New session", keys: "Ctrl+N" },
    { id: "commands.toggleSidebar", label: "Toggle sidebar", keys: "Ctrl+B" },
  ];

  it("renders title, translated rows and the close affordance", () => {
    render(
      <ShortcutsDialogShell
        onClose={() => {}}
        title="Keyboard shortcuts"
        closeLabel="Close"
        rows={rows}
      />,
    );
    expect(screen.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeVisible();
    expect(screen.getByText("New session")).toBeVisible();
    expect(screen.getByText("Ctrl+N")).toBeVisible();
    expect(screen.getByRole("button", { name: "Close" })).toBeVisible();
  });

  it("closes via the close button, Escape and overlay click", () => {
    const onClose = vi.fn();
    const { unmount } = render(
      <ShortcutsDialogShell onClose={onClose} title="t" closeLabel="Close" rows={rows} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);

    // 遮罩自身点击关闭；点击对话框内部不关闭。OverlayFrame 已 portal 到 body，
    // 遮罩 = dialog 的父元素。
    const overlay = screen.getByRole("dialog").parentElement as HTMLElement;
    fireEvent.click(overlay);
    expect(onClose).toHaveBeenCalledTimes(3);
    fireEvent.click(screen.getByRole("dialog"));
    expect(onClose).toHaveBeenCalledTimes(3);
    unmount();
  });
});

describe("ToastViewport", () => {
  const noop = () => {};

  it("renders queued items with role by severity and the close label", () => {
    render(
      <ToastViewport
        items={[
          { id: 1, type: "error", message: "boom", count: 1 },
          { id: 2, type: "info", message: "hi again", count: 3 },
        ]}
        dismiss={noop}
        pause={noop}
        resume={noop}
        closeLabel="Close notice"
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("boom");
    expect(screen.getByRole("status")).toHaveTextContent("hi again");
    // 重复计数徽标渲染聚合次数
    expect(screen.getByRole("status")).toHaveTextContent("3");
    expect(screen.getAllByRole("button", { name: "Close notice" })).toHaveLength(2);
  });

  it("invokes dismiss when the per-item close button is clicked", () => {
    const dismiss = vi.fn();
    render(
      <ToastViewport
        items={[{ id: 7, type: "success", message: "done", count: 1 }]}
        dismiss={dismiss}
        pause={noop}
        resume={noop}
        closeLabel="Close"
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(dismiss).toHaveBeenCalledWith(7);
  });

  it("container has no aria-live: each item is already a live region by role", () => {
    const { container } = render(
      <ToastViewport
        items={[{ id: 1, type: "info", message: "hi", count: 1 }]}
        dismiss={noop}
        pause={noop}
        resume={noop}
        closeLabel="Close"
      />,
    );
    expect(container.firstElementChild).not.toHaveAttribute("aria-live");
  });

  it("pauses the countdown while keyboard focus is inside an item", () => {
    const pause = vi.fn();
    const resume = vi.fn();
    render(
      <ToastViewport
        items={[{ id: 7, type: "info", message: "hi", count: 1 }]}
        dismiss={noop}
        pause={pause}
        resume={resume}
        closeLabel="Close"
      />,
    );
    const closeButton = screen.getByRole("button", { name: "Close" });
    fireEvent.focus(closeButton);
    expect(pause).toHaveBeenCalledWith(7);
    fireEvent.blur(closeButton);
    expect(resume).toHaveBeenCalledWith(7);
  });
});
