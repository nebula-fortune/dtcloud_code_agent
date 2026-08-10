import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BottomPanelBar } from "./BottomPanelBar";

describe("BottomPanelBar", () => {
  it("exposes tabs and a separate close action", () => {
    const onSelect = vi.fn();
    const onClose = vi.fn();
    render(<BottomPanelBar activeTab="terminal" onSelect={onSelect} onClose={onClose} />);

    expect(screen.getByRole("tab", { name: "panel.bottom.terminal" })).toHaveAttribute("aria-selected", "true");
    fireEvent.click(screen.getByRole("tab", { name: "panel.bottom.diff" }));
    fireEvent.click(screen.getByRole("button", { name: "panel.bottom.close" }));

    expect(onSelect).toHaveBeenCalledWith("diff");
    expect(onClose).toHaveBeenCalledOnce();
  });
});
