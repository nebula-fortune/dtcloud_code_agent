import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ShortcutsDialog } from "./ShortcutsDialog";

describe("ShortcutsDialog", () => {
  it("lists existing global shortcuts with dialog semantics", () => {
    render(<ShortcutsDialog onClose={vi.fn()} />);
    const dialog = screen.getByRole("dialog", { name: "shortcuts.title" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveTextContent("Ctrl+Shift+P");
    expect(dialog).toHaveTextContent("Ctrl+J");
  });

  it("closes on Escape and restores focus to the trigger", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const onClose = vi.fn();
    const { unmount } = render(<ShortcutsDialog onClose={onClose} />);

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });
});
