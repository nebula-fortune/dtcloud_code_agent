import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { EditorEmptyState } from "./EditorEmptyState";

describe("EditorEmptyState", () => {
  it("exposes the primary workspace actions", () => {
    const onBrowseFiles = vi.fn();
    const onQuickOpen = vi.fn();
    const onOpenTerminal = vi.fn();

    render(
      <EditorEmptyState
        onBrowseFiles={onBrowseFiles}
        onQuickOpen={onQuickOpen}
        onOpenTerminal={onOpenTerminal}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "codeEditor.browseFiles" }));
    fireEvent.click(screen.getByRole("button", { name: "codeEditor.quickOpen" }));
    fireEvent.click(screen.getByRole("button", { name: "codeEditor.openTerminal" }));

    expect(onBrowseFiles).toHaveBeenCalledOnce();
    expect(onQuickOpen).toHaveBeenCalledOnce();
    expect(onOpenTerminal).toHaveBeenCalledOnce();
  });
});
