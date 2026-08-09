import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { UnsavedChangesDialog } from "./UnsavedChangesDialog";

describe("UnsavedChangesDialog", () => {
  it("offers save, discard and cancel actions", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" onResult={onResult} />);

    expect(screen.getByRole("alertdialog")).toHaveTextContent("app.unsaved.description");
    fireEvent.click(screen.getByRole("button", { name: "common.save" }));
    fireEvent.click(screen.getByRole("button", { name: "app.unsaved.discard" }));
    fireEvent.click(screen.getByRole("button", { name: "common.cancel" }));
    expect(onResult.mock.calls).toEqual([["save"], ["discard"], ["cancel"]]);
  });

  it("treats Escape as cancel", () => {
    const onResult = vi.fn();
    render(<UnsavedChangesDialog fileName="App.tsx" onResult={onResult} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onResult).toHaveBeenCalledWith("cancel");
  });

  it("restores focus after closing", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const { unmount } = render(<UnsavedChangesDialog fileName="App.tsx" onResult={vi.fn()} />);

    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });
});
