import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ConfirmDialog } from "./ConfirmDialog";

describe("ConfirmDialog", () => {
  it("cancels on Escape and restores focus", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const onResult = vi.fn();
    const { unmount } = render(
      <ConfirmDialog state={{ open: true, message: "Delete item?", danger: true }} onResult={onResult} />,
    );

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onResult).toHaveBeenCalledWith(false);
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("uses cancel as the safe default for destructive actions", () => {
    render(<ConfirmDialog state={{ open: true, message: "Delete item?", danger: true }} onResult={vi.fn()} />);
    expect(screen.getByRole("button", { name: "common.cancel" })).toHaveFocus();
  });

  it("exposes dialog semantics with the message as accessible name", () => {
    render(<ConfirmDialog state={{ open: true, message: "Delete item?" }} onResult={vi.fn()} />);
    const dialog = screen.getByRole("dialog", { name: "Delete item?" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
  });

  it("traps Tab focus within the dialog", () => {
    render(<ConfirmDialog state={{ open: true, message: "Delete item?", danger: true }} onResult={vi.fn()} />);
    const cancel = screen.getByRole("button", { name: "common.cancel" });
    const confirm = screen.getByRole("button", { name: "common.confirm" });

    expect(cancel).toHaveFocus();
    // 首元素上 Shift+Tab → 绕回末元素
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(confirm).toHaveFocus();
    // 末元素上 Tab → 绕回首元素
    fireEvent.keyDown(window, { key: "Tab" });
    expect(cancel).toHaveFocus();
  });

  it("keeps focus management inactive while closed", () => {
    const { rerender } = render(
      <ConfirmDialog state={{ open: false, message: "Delete item?" }} onResult={vi.fn()} />,
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    rerender(<ConfirmDialog state={{ open: true, message: "Delete item?" }} onResult={vi.fn()} />);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});
