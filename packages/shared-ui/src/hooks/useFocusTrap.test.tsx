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
});
