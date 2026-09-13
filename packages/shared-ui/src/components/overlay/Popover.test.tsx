import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useRef, useState } from "react";
import { Popover } from "./Popover";

afterEach(() => {
  vi.restoreAllMocks();
});

function Harness({ onClose = () => {} }: { onClose?: () => void }) {
  const anchorRef = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={anchorRef} type="button">更多</button>
      <Popover open onClose={onClose} anchorRef={anchorRef} label="更多功能">
        <button type="button">面板项</button>
      </Popover>
    </>
  );
}

describe("Popover", () => {
  it("closed 渲染 null；open 时 portal 到 body 并渲染自定义内容", () => {
    const onClose = vi.fn();
    function Controlled() {
      const [open, setOpen] = useState(false);
      const anchorRef = useRef<HTMLButtonElement>(null);
      return (
        <>
          <button ref={anchorRef} type="button" onClick={() => setOpen((v) => !v)}>更多</button>
          <Popover open={open} onClose={() => setOpen(false)} anchorRef={anchorRef} label="更多功能">
            <div>自定义网格内容</div>
          </Popover>
        </>
      );
    }
    render(<Controlled />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    const popover = screen.getByRole("dialog", { name: "更多功能" });
    expect(popover.parentElement).toBe(document.body);
    expect(screen.getByText("自定义网格内容")).toBeInTheDocument();
    // 非模态：无 aria-modal
    expect(popover).not.toHaveAttribute("aria-modal");
    // 焦点进容器本身（Tab 不圈禁）
    expect(popover).toHaveFocus();
    void onClose;
  });

  it("按 anchorRef 定位（bottom-start）并 clamp 在视口内", () => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      left: 900, top: 700, right: 960, bottom: 730, width: 60, height: 30, x: 900, y: 700,
      toJSON: () => ({}),
    } as DOMRect);
    render(<Harness />);
    const popover = screen.getByRole("dialog");
    // left = 900（上限 1024-60-8=956，不触发 clamp）
    expect(popover.style.left).toBe("900px");
    // top 期望 730+4=734，但浮层同 mock 高 30 → clamp 到 768-30-8=730
    expect(popover.style.top).toBe("730px");
  });

  it("Esc 关闭并还原焦点到触发元素；外点/滚动关闭；点内部不关闭", () => {
    const onClose = vi.fn();
    render(<Harness onClose={onClose} />);
    const anchor = screen.getByRole("button", { name: "更多" });
    const popover = screen.getByRole("dialog");
    expect(popover).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(anchor).toHaveFocus();

    fireEvent.pointerDown(screen.getByRole("button", { name: "面板项" }));
    expect(onClose).toHaveBeenCalledTimes(1); // 内部点击不算外点
    fireEvent.pointerDown(document.body);
    expect(onClose).toHaveBeenCalledTimes(2);

    fireEvent.scroll(document);
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("点击触发元素本身不算外点（由调用方 toggle）", () => {
    const onClose = vi.fn();
    render(<Harness onClose={onClose} />);
    fireEvent.pointerDown(screen.getByRole("button", { name: "更多" }));
    expect(onClose).not.toHaveBeenCalled();
  });
});
