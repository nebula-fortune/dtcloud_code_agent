import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BottomPanelBar } from "./BottomPanelBar";

function renderBar() {
  const onSelect = vi.fn();
  const onClose = vi.fn();
  render(<BottomPanelBar activeTab="terminal" onSelect={onSelect} onClose={onClose} />);
  return { onSelect, onClose };
}

describe("BottomPanelBar", () => {
  it("exposes tabs and a separate close action", () => {
    const { onSelect, onClose } = renderBar();

    expect(screen.getByRole("tab", { name: "panel.bottom.terminal" })).toHaveAttribute("aria-selected", "true");
    fireEvent.click(screen.getByRole("tab", { name: "panel.bottom.diff" }));
    fireEvent.click(screen.getByRole("button", { name: "panel.bottom.close" }));

    expect(onSelect).toHaveBeenCalledWith("diff");
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("collapses the panel when the active tab is clicked again", () => {
    const { onSelect, onClose } = renderBar();

    fireEvent.click(screen.getByRole("tab", { name: "panel.bottom.terminal" }));

    expect(onClose).toHaveBeenCalledOnce();
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("keeps a single tab stop and moves activation with arrow keys", () => {
    const { onSelect } = renderBar();

    const tabs = screen.getAllByRole("tab");
    expect(tabs).toHaveLength(8);
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1, -1, -1, -1, -1, -1]);
    for (const tab of tabs) {
      expect(tab).toHaveAttribute("aria-controls", "bottom-panel-content");
    }

    fireEvent.keyDown(tabs[0]!, { key: "ArrowRight" });
    expect(onSelect).toHaveBeenCalledWith("diff");
    fireEvent.keyDown(tabs[0]!, { key: "ArrowLeft" });
    expect(onSelect).toHaveBeenCalledWith("figma");
    fireEvent.keyDown(tabs[0]!, { key: "End" });
    expect(onSelect).toHaveBeenLastCalledWith("figma");
    fireEvent.keyDown(tabs[0]!, { key: "Home" });
    expect(onSelect).toHaveBeenLastCalledWith("terminal");
  });
});
