import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ConfirmActionDialog } from "./ConfirmActionDialog";

function renderDialog(props: Partial<Parameters<typeof ConfirmActionDialog>[0]> = {}) {
  return render(
    <ConfirmActionDialog
      title="Delete files"
      description="These files will be removed."
      items={["a.ts", "b.ts"]}
      confirmLabel="Delete"
      onConfirm={vi.fn()}
      onCancel={vi.fn()}
      {...props}
    />,
  );
}

describe("ConfirmActionDialog", () => {
  it("exposes dialog semantics labelled by its title", () => {
    renderDialog();
    const dialog = screen.getByRole("dialog", { name: "Delete files" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAttribute("aria-describedby", "confirm-action-description");
  });

  it("cancels on Escape and restores focus to the trigger", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const onCancel = vi.fn();
    const { unmount } = renderDialog({ onCancel });

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledOnce();
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("ignores Escape while busy", () => {
    const onCancel = vi.fn();
    renderDialog({ busy: true, onCancel });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("traps Tab focus within the dialog", () => {
    renderDialog();
    const cancel = screen.getByRole("button", { name: "common.cancel" });
    const confirm = screen.getByRole("button", { name: "Delete" });

    // 初始焦点在取消按钮上
    expect(cancel).toHaveFocus();
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(confirm).toHaveFocus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(cancel).toHaveFocus();
  });
});
