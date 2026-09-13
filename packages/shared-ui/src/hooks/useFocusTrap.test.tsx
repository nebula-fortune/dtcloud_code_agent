import { fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { useFocusTrap } from "./useFocusTrap";

function Harness({ active = true, onEscape }: { active?: boolean; onEscape?: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useFocusTrap(ref, { active, onEscape });
  if (!active) return null;
  return (
    <div ref={ref} data-testid="trap">
      <button type="button">first</button>
      <button type="button">second</button>
    </div>
  );
}

describe("useFocusTrap", () => {
  it("moves focus into the container and traps Tab in a cycle", () => {
    render(<Harness />);
    const first = screen.getByRole("button", { name: "first" });
    const second = screen.getByRole("button", { name: "second" });

    expect(first).toHaveFocus();
    // jsdom 不实现 Tab 的原生焦点移动，只验证陷阱的环绕行为
    second.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(first).toHaveFocus();
    // 首元素上 Shift+Tab → 绕回末元素
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(second).toHaveFocus();
  });

  it("calls onEscape with default prevented", () => {
    const onEscape = vi.fn();
    render(<Harness onEscape={onEscape} />);
    const event = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(event);
    expect(onEscape).toHaveBeenCalledOnce();
    expect(event.defaultPrevented).toBe(true);
  });

  it("restores focus to the trigger on deactivate and on unmount", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();

    const { rerender, unmount } = render(<Harness />);
    expect(trigger).not.toHaveFocus();

    // active: true → false（对话框关闭但组件仍挂载）
    rerender(<Harness active={false} />);
    expect(trigger).toHaveFocus();

    rerender(<Harness active />);
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("does not steal focus while inactive", () => {
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    render(<Harness active={false} />);
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("falls back to focusing the container when no focusable element exists", () => {
    function Empty() {
      const ref = useRef<HTMLDivElement>(null);
      useFocusTrap(ref);
      return <div ref={ref} tabIndex={-1} data-testid="trap" />;
    }
    render(<Empty />);
    expect(screen.getByTestId("trap")).toHaveFocus();
  });

  it("nested traps: only the topmost trap responds to Escape", () => {
    const outerEscape = vi.fn();
    const innerEscape = vi.fn();
    render(
      <>
        <Harness onEscape={outerEscape} />
        <Harness onEscape={innerEscape} />
      </>,
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(outerEscape).not.toHaveBeenCalled();
    expect(innerEscape).toHaveBeenCalledOnce();
  });

  it("nested traps: Tab wrapping is handled only by the topmost trap", () => {
    render(
      <>
        <Harness />
        <Harness />
      </>,
    );
    const outerSecond = screen.getAllByRole("button", { name: "second" })[0]!;
    outerSecond.focus();
    // 外层 trap 不是栈顶，不应回绕；内层容器内 activeElement 不是末元素，也不回绕
    fireEvent.keyDown(window, { key: "Tab" });
    expect(outerSecond).toHaveFocus();
  });

  it("lower trap regains Escape handling after the top trap unmounts", () => {
    const outerEscape = vi.fn();
    const innerEscape = vi.fn();
    const { rerender } = render(
      <>
        <Harness key="outer" onEscape={outerEscape} />
        <Harness key="inner" onEscape={innerEscape} />
      </>,
    );
    rerender(<Harness key="outer" onEscape={outerEscape} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(outerEscape).toHaveBeenCalledOnce();
    expect(innerEscape).not.toHaveBeenCalled();
  });

  it("unmounting a lower trap first does not break the remaining top trap", () => {
    const outerEscape = vi.fn();
    const innerEscape = vi.fn();
    const { rerender } = render(
      <>
        <Harness key="outer" onEscape={outerEscape} />
        <Harness key="inner" onEscape={innerEscape} />
      </>,
    );
    rerender(<Harness key="inner" onEscape={innerEscape} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(innerEscape).toHaveBeenCalledOnce();
    expect(outerEscape).not.toHaveBeenCalled();
  });
});
