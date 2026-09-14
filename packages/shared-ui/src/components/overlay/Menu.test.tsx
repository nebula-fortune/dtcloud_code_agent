import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useRef } from "react";
import { Menu, type MenuItem } from "./Menu";

const ITEMS: readonly MenuItem[] = [
  { id: "open", label: "打开" },
  { id: "rename", label: "重命名" },
  { id: "disabled", label: "不可用项", disabled: true },
  { id: "delete", label: "删除", danger: true },
];

afterEach(() => {
  vi.restoreAllMocks();
});

function renderPointMenu(overrides: Partial<Parameters<typeof Menu>[0]> = {}) {
  const onClose = vi.fn();
  const onSelect = vi.fn();
  render(
    <Menu
      open
      onClose={onClose}
      onSelect={onSelect}
      anchorPoint={{ x: 100, y: 200 }}
      label="文件操作"
      items={ITEMS}
      {...overrides}
    />,
  );
  return { onClose, onSelect };
}

describe("Menu", () => {
  it("closed 渲染 null；open 时 portal 到 body 并带 menu 语义", () => {
    const onClose = vi.fn();
    const { rerender } = render(
      <Menu open={false} onClose={onClose} onSelect={() => {}} anchorPoint={{ x: 0, y: 0 }} items={ITEMS} />,
    );
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    rerender(
      <Menu open onClose={onClose} onSelect={() => {}} anchorPoint={{ x: 0, y: 0 }} items={ITEMS} label="文件操作" />,
    );
    const menu = screen.getByRole("menu", { name: "文件操作" });
    expect(menu.parentElement).toBe(document.body);
    expect(screen.getAllByRole("menuitem")).toHaveLength(4);
  });

  it("anchorPoint：按光标坐标定位并做视口 clamp", () => {
    renderPointMenu();
    const menu = screen.getByRole("menu");
    expect(menu.style.left).toBe("100px");
    expect(menu.style.top).toBe("200px");
  });

  it("anchorPoint 超出视口右下时 clamp 回边缘", () => {
    renderPointMenu({ anchorPoint: { x: 2000, y: 2000 } });
    const menu = screen.getByRole("menu");
    // jsdom 视口 1024×768，菜单尺寸 0×0 → clamp 到 innerW/H - 8
    expect(menu.style.left).toBe(`${window.innerWidth - 8}px`);
    expect(menu.style.top).toBe(`${window.innerHeight - 8}px`);
  });

  it("anchorRef：默认 bottom-start 对齐触发元素", () => {
    // 打开时的定位在 layout effect 内完成，rect 必须在渲染前 mock
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      left: 50, top: 60, right: 110, bottom: 84, width: 60, height: 24, x: 50, y: 60,
      toJSON: () => ({}),
    } as DOMRect);
    function Harness() {
      const anchorRef = useRef<HTMLButtonElement>(null);
      return (
        <>
          <button ref={anchorRef} type="button">触发</button>
          <Menu open onClose={() => {}} onSelect={() => {}} anchorRef={anchorRef} items={ITEMS} />
        </>
      );
    }
    render(<Harness />);
    const menu = screen.getByRole("menu");
    expect(menu.style.left).toBe("50px");
    expect(menu.style.top).toBe("88px"); // bottom 84 + gap 4
  });

  it("打开时焦点进首个可用菜单项，方向键/Home/End 循环导航且跳过 disabled", () => {
    renderPointMenu();
    const openItem = screen.getByRole("menuitem", { name: "打开" });
    expect(openItem).toHaveFocus();

    fireEvent.keyDown(openItem, { key: "ArrowDown" });
    expect(screen.getByRole("menuitem", { name: "重命名" })).toHaveFocus();
    // 跳过 disabled 项
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "重命名" }), { key: "ArrowDown" });
    expect(screen.getByRole("menuitem", { name: "删除" })).toHaveFocus();
    // 到底回绕
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "删除" }), { key: "ArrowDown" });
    expect(openItem).toHaveFocus();
    // End/Home
    fireEvent.keyDown(openItem, { key: "End" });
    expect(screen.getByRole("menuitem", { name: "删除" })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "删除" }), { key: "Home" });
    expect(openItem).toHaveFocus();
    // ArrowUp 从首项回绕到末项
    fireEvent.keyDown(openItem, { key: "ArrowUp" });
    expect(screen.getByRole("menuitem", { name: "删除" })).toHaveFocus();
  });

  it("选择菜单项：onSelect(id) 并自动关闭；danger/disabled 渲染", () => {
    const { onClose, onSelect } = renderPointMenu();
    const dangerItem = screen.getByRole("menuitem", { name: "删除" });
    expect(dangerItem.className).toContain("text-danger");
    expect(screen.getByRole("menuitem", { name: "不可用项" })).toBeDisabled();

    fireEvent.click(dangerItem);
    expect(onSelect).toHaveBeenCalledWith("delete");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("Esc 关闭并还原焦点到 anchorRef 触发元素", () => {
    const onClose = vi.fn();
    function Harness() {
      const anchorRef = useRef<HTMLButtonElement>(null);
      return (
        <>
          <button ref={anchorRef} type="button">触发</button>
          <Menu open onClose={onClose} onSelect={() => {}} anchorRef={anchorRef} items={ITEMS} />
        </>
      );
    }
    render(<Harness />);
    const anchor = screen.getByRole("button", { name: "触发" });
    // 打开后焦点在菜单内
    expect(screen.getByRole("menuitem", { name: "打开" })).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(anchor).toHaveFocus();
  });

  it("外点与滚动（capture）关闭；点菜单内不关闭", () => {
    const { onClose } = renderPointMenu();
    fireEvent.pointerDown(screen.getByRole("menu"));
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.pointerDown(document.body);
    expect(onClose).toHaveBeenCalledTimes(1);

    onClose.mockClear();
    fireEvent.scroll(document);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("trailing 渲染在 label 右侧（如已添加 ✓ 标记）", () => {
    renderPointMenu({
      items: [
        { id: "claude", label: "Claude", trailing: <span aria-hidden="true" data-testid="check">✓</span> },
        { id: "custom", label: "自定义" },
      ],
    });
    const item = screen.getByRole("menuitem", { name: "Claude" });
    const check = within(item).getByTestId("check");
    expect(check.parentElement?.className).toContain("ml-auto");
    expect(screen.getByRole("menuitem", { name: "自定义" })).toBeInTheDocument();
  });

  it("分隔线渲染 role=separator 且键盘导航跳过", () => {
    renderPointMenu({
      items: [
        { id: "a", label: "甲" },
        { type: "separator" },
        { id: "b", label: "乙" },
      ],
    });
    expect(screen.getByRole("separator")).toBeInTheDocument();
    // 分隔线不是 menuitem，焦点导航直接从甲跳到乙
    const first = screen.getByRole("menuitem", { name: "甲" });
    expect(first).toHaveFocus();
    fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(screen.getByRole("menuitem", { name: "乙" })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "乙" }), { key: "ArrowUp" });
    expect(first).toHaveFocus();
  });

  it("typeahead：首字符跳到匹配项，同前缀项间循环，多字符前缀递进匹配", () => {
    renderPointMenu({
      items: [
        { id: "open", label: "打开" },
        { id: "delete", label: "删除" },
        { id: "deleteCopy", label: "删除副本" },
      ],
    });
    // 焦点初始在首项（打开），输入“删”跳到下一个以“删”开头的项（删除）
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "打开" }), { key: "删" });
    expect(screen.getByRole("menuitem", { name: "删除" })).toHaveFocus();
    // 再按“删”：从删除之后环形扫描，跳到删除副本（同前缀项间循环）
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "删除" }), { key: "删" });
    expect(screen.getByRole("menuitem", { name: "删除副本" })).toHaveFocus();
    // 再按“删”：环形回到删除
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "删除副本" }), { key: "删" });
    expect(screen.getByRole("menuitem", { name: "删除" })).toHaveFocus();

    // 英文项验证多字符前缀：r → Rename，re → 仍在 Rename，rem → Remove
    cleanup();
    render(
      <Menu
        open
        onClose={() => {}}
        onSelect={() => {}}
        anchorPoint={{ x: 0, y: 0 }}
        items={[
          { id: "open", label: "Open" },
          { id: "rename", label: "Rename" },
          { id: "remove", label: "Remove" },
        ]}
      />,
    );
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Open" }), { key: "r" });
    expect(screen.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Rename" }), { key: "e" });
    expect(screen.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Rename" }), { key: "m" });
    expect(screen.getByRole("menuitem", { name: "Remove" })).toHaveFocus();
  });

  it("typeahead 空闲超 1s 后缓冲重置", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1000);
    renderPointMenu({
      items: [
        { id: "open", label: "Open" },
        { id: "rename", label: "Rename" },
      ],
    });
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Open" }), { key: "r" });
    expect(screen.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
    // 快进 1.1s：缓冲应清空，再按 r 仍匹配 Rename（重新开始而非前缀 “rr”）
    vi.advanceTimersByTime(1100);
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Rename" }), { key: "r" });
    expect(screen.getByRole("menuitem", { name: "Rename" })).toHaveFocus();
    vi.useRealTimers();
  });
});
