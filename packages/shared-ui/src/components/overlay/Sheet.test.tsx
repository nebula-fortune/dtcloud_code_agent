import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Sheet } from "./Sheet";

function Harness({ open, onClose = () => {} }: { open: boolean; onClose?: () => void }) {
  return (
    <Sheet open={open} onClose={onClose} label="更多功能">
      <button type="button">sheet 项</button>
    </Sheet>
  );
}

describe("Sheet", () => {
  it("closed 渲染 null；open 渲染 dialog 语义", () => {
    const { rerender } = render(<Harness open={false} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    rerender(<Harness open />);
    const dialog = screen.getByRole("dialog", { name: "更多功能" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog.className).toContain("rounded-t-xl");
  });

  it("Esc 与 backdrop 点击关闭", () => {
    const onClose = vi.fn();
    render(<Harness open onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    const backdrop = screen.getByRole("dialog").parentElement as HTMLElement;
    fireEvent.click(backdrop);
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole("dialog"));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("下滑超过阈值松手关闭，未超过则回弹", () => {
    const onClose = vi.fn();
    render(<Harness open onClose={onClose} />);
    const sheet = screen.getByRole("dialog");

    // 小幅下滑：回弹（transform 复位，不关闭）
    fireEvent.touchStart(sheet, { touches: [{ clientY: 100 }] });
    fireEvent.touchMove(sheet, { touches: [{ clientY: 140 }] });
    expect(sheet.style.transform).toBe("translateY(40px)");
    expect(sheet.style.transition).toBe("none");
    fireEvent.touchEnd(sheet);
    expect(onClose).not.toHaveBeenCalled();
    expect(sheet.style.transform).not.toBe("translateY(40px)");

    // 超过 80px：关闭
    fireEvent.touchStart(sheet, { touches: [{ clientY: 100 }] });
    fireEvent.touchMove(sheet, { touches: [{ clientY: 220 }] });
    fireEvent.touchEnd(sheet);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
