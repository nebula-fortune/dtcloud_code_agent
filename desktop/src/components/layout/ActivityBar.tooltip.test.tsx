import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ActivityBar } from "./ActivityBar";

describe("ActivityBar tooltips", () => {
  it("shows a shared Tooltip on focus and hides it on blur", async () => {
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} />);
    const explorerButton = screen.getByRole("button", { name: "sidebar.explorer" });

    fireEvent.focus(explorerButton);
    const tooltip = await screen.findByRole("tooltip", {}, { timeout: 1000 });
    // explorer 入口额外标注全局快捷键 Ctrl+B
    expect(tooltip).toHaveTextContent("sidebar.explorer (Ctrl+B)");

    fireEvent.blur(explorerButton);
    await waitFor(() => expect(screen.queryByRole("tooltip")).not.toBeInTheDocument());
  });

  it("keeps tooltips off the native title attribute", () => {
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} />);
    for (const button of screen.getAllByRole("button")) {
      expect(button).not.toHaveAttribute("title");
    }
  });
});
