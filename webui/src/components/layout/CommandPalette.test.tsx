import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CommandPalette } from "./CommandPalette";

function renderPalette(props: Partial<Parameters<typeof CommandPalette>[0]> = {}) {
  return render(
    <CommandPalette
      onClose={vi.fn()}
      onNewSession={vi.fn()}
      onToggleTheme={vi.fn()}
      onToggleSidebar={vi.fn()}
      onShowShortcuts={vi.fn()}
      {...props}
    />,
  );
}

describe("CommandPalette", () => {
  it("exposes combobox/listbox semantics with aria-activedescendant", () => {
    renderPalette();
    const input = screen.getByRole("combobox");
    expect(input).toHaveAttribute("aria-controls", "command-palette-results");
    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(input).toHaveAttribute("aria-activedescendant", "palette-item-0");

    const options = screen.getAllByRole("option");
    expect(options[0]).toHaveAttribute("aria-selected", "true");
    expect(options[1]).toHaveAttribute("aria-selected", "false");

    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input).toHaveAttribute("aria-activedescendant", "palette-item-1");
    expect(screen.getAllByRole("option")[1]).toHaveAttribute("aria-selected", "true");
  });

  it("wraps keyboard selection around both ends", () => {
    renderPalette();
    const input = screen.getByRole("combobox");
    const count = screen.getAllByRole("option").length;

    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input).toHaveAttribute("aria-activedescendant", `palette-item-${count - 1}`);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input).toHaveAttribute("aria-activedescendant", "palette-item-0");
  });

  it("annotates commands with their keyboard shortcuts", () => {
    renderPalette();
    const newSession = screen.getByRole("option", { name: /新建会话/ });
    expect(newSession.querySelector("kbd")).toHaveTextContent("Ctrl+N");
  });

  it("offers a keyboard-shortcuts command that opens the shortcuts dialog", () => {
    const onShowShortcuts = vi.fn();
    const onClose = vi.fn();
    renderPalette({ onShowShortcuts, onClose });

    fireEvent.click(screen.getByRole("option", { name: /键盘快捷键/ }));
    expect(onShowShortcuts).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("closes on Escape and restores focus to the trigger", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const onClose = vi.fn();
    const { unmount } = renderPalette({ onClose });

    fireEvent.keyDown(screen.getByRole("combobox"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("closes when clicking the Modal backdrop, not the dialog itself", () => {
    const onClose = vi.fn();
    renderPalette({ onClose });

    const dialog = screen.getByRole("dialog", { name: "命令面板" });
    fireEvent.click(dialog);
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(dialog.parentElement as HTMLElement);
    expect(onClose).toHaveBeenCalledOnce();
  });
});
