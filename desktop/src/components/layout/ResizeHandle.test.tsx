import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ResizeHandle } from "./ResizeHandle";

describe("ResizeHandle", () => {
  it("reports drag deltas via global mouse listeners", () => {
    const onResize = vi.fn();
    render(<ResizeHandle direction="horizontal" onResize={onResize} />);

    fireEvent.mouseDown(screen.getByRole("separator"), { clientX: 100 });
    fireEvent.mouseMove(document, { clientX: 130 });
    fireEvent.mouseMove(document, { clientX: 110 });

    expect(onResize).toHaveBeenNthCalledWith(1, 30);
    expect(onResize).toHaveBeenNthCalledWith(2, -20);
    expect(document.body.style.cursor).toBe("col-resize");

    fireEvent.mouseUp(document);
    expect(document.body.style.cursor).toBe("");
    fireEvent.mouseMove(document, { clientX: 200 });
    expect(onResize).toHaveBeenCalledTimes(2);
  });

  it("removes global listeners and restores body styles when unmounted mid-drag", () => {
    const onResize = vi.fn();
    const { unmount } = render(<ResizeHandle direction="vertical" onResize={onResize} />);

    fireEvent.mouseDown(screen.getByRole("separator"), { clientY: 50 });
    expect(document.body.style.cursor).toBe("row-resize");
    expect(document.body.style.userSelect).toBe("none");

    unmount();
    expect(document.body.style.cursor).toBe("");
    expect(document.body.style.userSelect).toBe("");

    fireEvent.mouseMove(document, { clientY: 90 });
    fireEvent.mouseUp(document);
    expect(onResize).not.toHaveBeenCalled();
  });

  it("supports keyboard resizing", () => {
    const onResize = vi.fn();
    render(<ResizeHandle direction="horizontal" onResize={onResize} />);
    const handle = screen.getByRole("separator");

    fireEvent.keyDown(handle, { key: "ArrowLeft" });
    fireEvent.keyDown(handle, { key: "ArrowRight" });

    expect(onResize).toHaveBeenNthCalledWith(1, -12);
    expect(onResize).toHaveBeenNthCalledWith(2, 12);
  });
});
