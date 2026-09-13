import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { Modal } from "./Modal";

function mockReducedMotion(matches: boolean) {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    configurable: true,
    value: (query: string) => ({
      matches,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }),
  });
}

afterEach(() => {
  vi.useRealTimers();
  delete (window as { matchMedia?: unknown }).matchMedia;
});

function Harness({ open, onClose = () => {} }: { open: boolean; onClose?: () => void }) {
  return (
    <Modal open={open} onClose={onClose} label="测试对话框" size="md">
      <button type="button">内部按钮</button>
    </Modal>
  );
}

describe("Modal", () => {
  it("closed 渲染 null；open 渲染 dialog 语义与尺寸档", () => {
    const { rerender } = render(<Harness open={false} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    rerender(<Harness open />);
    const dialog = screen.getByRole("dialog", { name: "测试对话框" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog.className).toContain("max-w-md");
  });

  it("Esc 关闭且监听仅在 open 时挂载", () => {
    const onClose = vi.fn();
    const { rerender } = render(<Harness open onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    // 关闭后（退场窗口内 DOM 仍在）Esc 不再触发
    rerender(<Harness open={false} onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("点击 backdrop 关闭，点击内容不关闭", () => {
    const onClose = vi.fn();
    render(<Harness open onClose={onClose} />);
    const backdrop = screen.getByRole("dialog").parentElement as HTMLElement;
    fireEvent.click(backdrop);
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("dialog"));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("打开时焦点进入容器内首个可聚焦元素", () => {
    render(<Harness open />);
    expect(screen.getByRole("button", { name: "内部按钮" })).toHaveFocus();
  });

  it("内容无可聚焦元素时焦点落在对话框容器上", () => {
    render(
      <Modal open onClose={() => {}} label="空面板"><div>仅文本</div></Modal>,
    );
    expect(screen.getByRole("dialog", { name: "空面板" })).toHaveFocus();
  });

  it("关闭时焦点归还打开前的触发元素", () => {
    function Controlled() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>打开</button>
          <Modal open={open} onClose={() => setOpen(false)} label="测试对话框">
            <button type="button" onClick={() => setOpen(false)}>内部关闭</button>
          </Modal>
        </>
      );
    }
    vi.useFakeTimers();
    render(<Controlled />);
    const opener = screen.getByRole("button", { name: "打开" });
    opener.focus();
    fireEvent.click(opener);
    expect(screen.getByRole("button", { name: "内部关闭" })).toHaveFocus();

    fireEvent.click(screen.getByRole("button", { name: "内部关闭" }));
    // 焦点陷阱在 open→false 时立即归还（不等退场动画播完）
    expect(opener).toHaveFocus();
  });

  it("退场动画保留挂载一个 durationNormal 窗口后卸载", () => {
    vi.useFakeTimers();
    const { rerender } = render(<Harness open />);
    rerender(<Harness open={false} />);
    // 退场窗口内 DOM 仍在（transition 播放中）
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    act(() => { vi.advanceTimersByTime(200); });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("prefers-reduced-motion：无 transition，关闭立即卸载", () => {
    mockReducedMotion(true);
    vi.useFakeTimers();
    const { rerender } = render(<Harness open />);
    expect(screen.getByRole("dialog").style.transition).toBe("none");

    rerender(<Harness open={false} />);
    // 不需要推进计时器即卸载
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("非 reduced-motion：transition 使用 token 变量", () => {
    mockReducedMotion(false);
    render(<Harness open />);
    const transition = screen.getByRole("dialog").style.transition;
    expect(transition).toContain("var(--duration-normal)");
    expect(transition).toContain("var(--ease-enter)");
  });

  it("position=top 顶部定位（命令面板），默认 center 居中", () => {
    const { rerender } = render(
      <Modal open onClose={() => {}} label="面板"><div /></Modal>,
    );
    const backdrop = screen.getByRole("dialog").parentElement as HTMLElement;
    expect(backdrop.className).toContain("items-center");
    expect(backdrop.className).not.toContain("pt-[12vh]");

    rerender(<Modal open onClose={() => {}} label="面板" position="top"><div /></Modal>);
    expect(backdrop.className).toContain("items-start");
    expect(backdrop.className).toContain("pt-[12vh]");
  });
});
