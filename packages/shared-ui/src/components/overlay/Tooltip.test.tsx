import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Tooltip } from "./Tooltip";

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function Harness({ delayMs, side }: { delayMs?: number; side?: "top" | "bottom" | "left" | "right" }) {
  return (
    <Tooltip content="提示内容" delayMs={delayMs} side={side}>
      <button type="button">触发</button>
    </Tooltip>
  );
}

function mockTriggerRect(wrapper: HTMLElement) {
  vi.spyOn(wrapper, "getBoundingClientRect").mockReturnValue({
    left: 100, top: 100, right: 140, bottom: 132, width: 40, height: 32, x: 100, y: 100,
    toJSON: () => ({}),
  } as DOMRect);
}

describe("Tooltip", () => {
  it("hover 延迟显示，移出隐藏；aria-describedby 接线", () => {
    vi.useFakeTimers();
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "触发" });
    fireEvent.mouseEnter(trigger);
    // 默认 300ms 延迟未到：不显示
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    act(() => { vi.advanceTimersByTime(300); });
    const tip = screen.getByRole("tooltip");
    expect(tip).toHaveTextContent("提示内容");
    expect(trigger).toHaveAttribute("aria-describedby", tip.id);

    fireEvent.mouseLeave(trigger);
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    expect(trigger).not.toHaveAttribute("aria-describedby");
  });

  it("自定义 delayMs 生效", () => {
    vi.useFakeTimers();
    render(<Harness delayMs={500} />);
    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    act(() => { vi.advanceTimersByTime(200); });
    expect(screen.getByRole("tooltip")).toBeInTheDocument();
  });

  it("focus 显示，blur 隐藏（键盘可达）", () => {
    vi.useFakeTimers();
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "触发" });
    fireEvent.focus(trigger);
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeInTheDocument();

    fireEvent.blur(trigger);
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("Esc 隐藏已显示的 tooltip", () => {
    vi.useFakeTimers();
    render(<Harness />);
    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("Esc 被 tooltip 消费时阻止传播，不连带关闭外层模态", () => {
    vi.useFakeTimers();
    // 模拟 OverlayFrame 的冒泡监听（注册更早，挂在 window 上）
    const onModalEscape = vi.fn();
    window.addEventListener("keydown", onModalEscape);
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "触发" });
    fireEvent.mouseEnter(trigger);
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeInTheDocument();

    fireEvent.keyDown(trigger, { key: "Escape", bubbles: true });
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    expect(onModalEscape).not.toHaveBeenCalled();
    window.removeEventListener("keydown", onModalEscape);
  });

  it("portal 到 document.body（不被 overflow 容器裁剪）并按触发元素 rect 定位", () => {
    vi.useFakeTimers();
    const { container } = render(<Harness side="right" />);
    const wrapper = container.firstElementChild as HTMLElement;
    mockTriggerRect(wrapper);

    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });

    const tip = screen.getByRole("tooltip");
    // portal：tooltip 不是包裹 span 的后代，直接挂在 body 下
    expect(wrapper.contains(tip)).toBe(false);
    expect(tip.parentElement).toBe(document.body);
    // side=right：left = rect.right + 5px 间距，垂直居中
    expect(tip.style.left).toBe("145px");
    expect(tip.style.top).toBe("116px");
    expect(tip.style.transform).toBe("translateY(-50%)");
    expect(tip.className).toContain("fixed");
  });

  it("side=top 定位在触发元素上方并水平居中", () => {
    vi.useFakeTimers();
    const { container } = render(<Harness side="top" />);
    mockTriggerRect(container.firstElementChild as HTMLElement);

    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });

    const tip = screen.getByRole("tooltip");
    expect(tip.style.top).toBe("95px");
    expect(tip.style.left).toBe("120px");
    expect(tip.style.transform).toBe("translate(-50%, -100%)");
  });

  it("显示期间容器滚动（capture）或 resize 时关闭", () => {
    vi.useFakeTimers();
    render(<Harness />);
    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeInTheDocument();

    // scroll 不冒泡，capture 监听应捕获容器内滚动
    fireEvent.scroll(document);
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeInTheDocument();
    fireEvent(window, new Event("resize"));
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("side=right 但右侧空间不足时翻转到左侧（视口边缘 flip）", () => {
    vi.useFakeTimers();
    const { container } = render(<Harness side="right" />);
    // 触发元素贴近视口右缘（jsdom 默认 innerWidth=1024）：right=1040 + 间距 5 已超可用区
    mockTriggerRect(container.firstElementChild as HTMLElement);
    // jsdom 不做真实布局，offsetWidth/offsetHeight 恒为 0，不足以影响判定，直接用坐标驱动翻转
    const rightEdgeRect = container.firstElementChild!.getBoundingClientRect() as DOMRect;
    vi.spyOn(container.firstElementChild as HTMLElement, "getBoundingClientRect").mockReturnValue({
      ...rightEdgeRect,
      left: 1000, right: 1040, x: 1000,
    } as DOMRect);

    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });

    const tip = screen.getByRole("tooltip");
    // 翻转后：left = rect.left - 5，transform 变为右侧锚定（translateX(-100%)）
    expect(tip.style.left).toBe("995px");
    expect(tip.style.transform).toBe("translate(-100%, -50%)");
  });

  it("side=top 但上方空间不足时翻转到下方", () => {
    vi.useFakeTimers();
    const { container } = render(<Harness side="top" />);
    mockTriggerRect(container.firstElementChild as HTMLElement);
    const baseRect = container.firstElementChild!.getBoundingClientRect() as DOMRect;
    vi.spyOn(container.firstElementChild as HTMLElement, "getBoundingClientRect").mockReturnValue({
      ...baseRect,
      top: 2, bottom: 34, y: 2,
    } as DOMRect);

    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });

    const tip = screen.getByRole("tooltip");
    // top - 5 - tipHeight(0) = -3 < 8 放不下 → 翻到下方：top = bottom + 5
    expect(tip.style.top).toBe("39px");
    expect(tip.style.transform).toBe("translateX(-50%)");
  });

  it("居中轴越出视口时被钥制（贴边留 8px）", () => {
    vi.useFakeTimers();
    const { container } = render(<Harness side="top" />);
    mockTriggerRect(container.firstElementChild as HTMLElement);
    const baseRect = container.firstElementChild!.getBoundingClientRect() as DOMRect;
    vi.spyOn(container.firstElementChild as HTMLElement, "getBoundingClientRect").mockReturnValue({
      ...baseRect,
      left: 0, right: 40, x: 0,
    } as DOMRect);
    // jsdom 无布局，模拟 tip 宽度 200：中心点 20 会被钥到 8 + 100 = 108
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(200);

    fireEvent.mouseEnter(screen.getByRole("button", { name: "触发" }));
    act(() => { vi.advanceTimersByTime(300); });

    const tip = screen.getByRole("tooltip");
    expect(tip.style.left).toBe("108px");
  });

  it("wrapperClassName 追加到包裹 span（绝对定位触发元素场景）", () => {
    const { container } = render(
      <Tooltip content="显隐" wrapperClassName="absolute right-2 top-1/2">
        <button type="button">眼睛</button>
      </Tooltip>,
    );
    const wrapper = container.firstElementChild as HTMLElement;
    expect(wrapper.className).toContain("inline-flex");
    expect(wrapper.className).toContain("absolute");
    expect(wrapper.className).toContain("right-2");
  });
});
