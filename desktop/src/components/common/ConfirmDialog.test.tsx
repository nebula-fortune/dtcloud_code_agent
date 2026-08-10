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
});
