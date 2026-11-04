import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ActivityBar } from "./ActivityBar";

/** jsdom 没有 matchMedia；需要移动端分支时显式 mock。reduced-motion 恒 true，
 *  让 Sheet/Tooltip 跳过过渡动画立即到达终态（测试无需推进退场计时器）。 */
function mockMatchMedia(mobile: boolean) {
  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => {
    const matches = query.includes("max-width: 768px")
      ? mobile
      : query.includes("prefers-reduced-motion");
    return {
      matches,
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      onchange: null,
      dispatchEvent: vi.fn(),
    } as unknown as MediaQueryList;
  });
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ActivityBar", () => {
  it("provides direct mobile access to chat, files, sessions and more", () => {
    const onPanelClick = vi.fn();
    const onChatClick = vi.fn();
    render(<ActivityBar activePanel={null} onPanelClick={onPanelClick} onChatClick={onChatClick} onOpenCommandPalette={vi.fn()} />);

    const mobileNav = screen.getByRole("navigation", { name: "主要导航" });
    expect(mobileNav).toHaveTextContent("对话");
    expect(mobileNav).toHaveTextContent("文件");
    expect(mobileNav).toHaveTextContent("会话");
    expect(mobileNav).toHaveTextContent("更多");
    expect(mobileNav.querySelectorAll("button")).toHaveLength(4);

    const chatButtons = screen.getAllByRole("button", { name: "对话" });
    const fileButtons = screen.getAllByRole("button", { name: "文件" });
    fireEvent.click(chatButtons[chatButtons.length - 1]);
    fireEvent.click(fileButtons[fileButtons.length - 1]);
    expect(onChatClick).toHaveBeenCalledOnce();
    expect(onPanelClick).toHaveBeenCalledWith("explorer");
  });

  it("opens infrequent destinations from the desktop more popover", async () => {
    const onPanelClick = vi.fn();
    render(<ActivityBar activePanel={null} onPanelClick={onPanelClick} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: "更多功能" }));
    // 桌面浮层经 React.lazy + Popover 渲染，用 findBy 等 chunk 就位。默认
    // 1s 在全套件并行（25 文件抢 worker）下偶发不够——quality:quick 实爆
    // 一次、隔离跑 3/3 全过；放宽到 4s 只扩大等待上限，不改变断言语义。
    const sheet = await screen.findByRole("dialog", { name: "更多功能" }, { timeout: 4000 });
    expect(sheet).toHaveTextContent("源代码管理");
    expect(sheet).toHaveTextContent("设置");

    fireEvent.click(within(sheet).getByRole("button", { name: "源代码管理" }));
    expect(onPanelClick).toHaveBeenCalledWith("git");
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();
  });

  it("closes the desktop more popover on Escape and restores focus to the trigger", async () => {
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);
    const moreButton = screen.getByRole("button", { name: "更多功能" });

    fireEvent.click(moreButton);
    expect(await screen.findByRole("dialog", { name: "更多功能" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();
    expect(moreButton).toHaveFocus();
  });

  it("closes the desktop more popover on outside pointerdown and toggles from the anchor", async () => {
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);
    const moreButton = screen.getByRole("button", { name: "更多功能" });

    fireEvent.click(moreButton);
    expect(await screen.findByRole("dialog", { name: "更多功能" })).toBeInTheDocument();
    // 点击触发按钮本身不算外点：由按钮 onClick 完成 toggle 关闭
    fireEvent.click(moreButton);
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();

    fireEvent.click(moreButton);
    expect(await screen.findByRole("dialog", { name: "更多功能" })).toBeInTheDocument();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();
  });

  it("renders the more sheet as a bottom Sheet on mobile and closes on select", () => {
    mockMatchMedia(true);
    const onPanelClick = vi.fn();
    render(<ActivityBar activePanel={null} onPanelClick={onPanelClick} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    const sheet = screen.getByRole("dialog", { name: "更多功能" });
    expect(sheet).toHaveTextContent("源代码管理");

    fireEvent.click(within(sheet).getByRole("button", { name: "源代码管理" }));
    expect(onPanelClick).toHaveBeenCalledWith("git");
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();
  });

  it("opens the command palette from the mobile more sheet", () => {
    mockMatchMedia(true);
    const onOpenCommandPalette = vi.fn();
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={onOpenCommandPalette} />);

    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    const sheet = screen.getByRole("dialog", { name: "更多功能" });
    fireEvent.click(within(sheet).getByRole("button", { name: "命令面板" }));
    expect(onOpenCommandPalette).toHaveBeenCalledOnce();
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();
  });

  it("does not offer the command palette entry in the desktop more popover", async () => {
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: "更多功能" }));
    const sheet = await screen.findByRole("dialog", { name: "更多功能" });
    expect(sheet).not.toHaveTextContent("命令面板");
  });

  it("closes the mobile sheet on Escape and on a downward drag past 80px", () => {
    mockMatchMedia(true);
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.getByRole("dialog", { name: "更多功能" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();

    // 小幅下拉（<80px）回弹不关；超过阈值松手才关。
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    const sheet = screen.getByRole("dialog", { name: "更多功能" });
    fireEvent.touchStart(sheet, { touches: [{ clientY: 100 }] });
    fireEvent.touchMove(sheet, { touches: [{ clientY: 150 }] });
    fireEvent.touchEnd(sheet);
    expect(screen.getByRole("dialog", { name: "更多功能" })).toBeInTheDocument();

    fireEvent.touchStart(sheet, { touches: [{ clientY: 100 }] });
    fireEvent.touchMove(sheet, { touches: [{ clientY: 250 }] });
    fireEvent.touchEnd(sheet);
    expect(screen.queryByRole("dialog", { name: "更多功能" })).toBeNull();
  });

  it("pins the desktop more button outside the scrollable region so short windows keep it visible", () => {
    render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);

    // jsdom 无真实布局，用 DOM 结构断言：主列 items 在滚动区内，
    // "更多"在滚动区外、直接挂在 rail 底部（shrink-0 不被挤出视口）。
    const moreButton = screen.getByRole("button", { name: "更多功能" });
    expect(moreButton.closest(".desktop-activity-scroll")).toBeNull();
    expect(moreButton.closest("nav")?.className).toContain("desktop-activity-bar");

    const explorerButton = screen
      .getAllByRole("button", { name: "文件" })
      .find((button) => button.hasAttribute("aria-pressed"))!;
    expect(explorerButton.closest(".desktop-activity-scroll")).not.toBeNull();
  });

  it("clears the active vertical indicator when the sidebar enters compact mode", () => {
    const onPanelClick = vi.fn();
    const onChatClick = vi.fn();
    const { rerender } = render(
      <ActivityBar activePanel="explorer" onPanelClick={onPanelClick} onChatClick={onChatClick} onOpenCommandPalette={vi.fn()} />
    );

    const explorerButton = screen.getAllByRole("button", { name: "文件" })[0];
    expect(explorerButton.querySelector("span")).not.toBeNull();

    rerender(<ActivityBar activePanel={null} onPanelClick={onPanelClick} onChatClick={onChatClick} onOpenCommandPalette={vi.fn()} />);
    expect(explorerButton.querySelector("span")).toBeNull();
  });

  it("shows a tooltip on desktop icon buttons and wires aria-describedby", () => {
    vi.useFakeTimers();
    try {
      render(<ActivityBar activePanel={null} onPanelClick={vi.fn()} onChatClick={vi.fn()} onOpenCommandPalette={vi.fn()} />);
      // 桌面主列按钮带 aria-pressed，移动底栏同名按钮没有。
      const explorerButton = screen
        .getAllByRole("button", { name: "文件" })
        .find((button) => button.hasAttribute("aria-pressed"))!;

      fireEvent.mouseOver(explorerButton);
      act(() => {
        vi.advanceTimersByTime(350);
      });
      const tooltip = screen.getByRole("tooltip");
      expect(tooltip).toHaveTextContent("文件");
      expect(explorerButton.getAttribute("aria-describedby")).toContain(tooltip.id);

      fireEvent.mouseOut(explorerButton);
      act(() => {
        vi.advanceTimersByTime(0);
      });
      expect(screen.queryByRole("tooltip")).toBeNull();
      expect(explorerButton).not.toHaveAttribute("aria-describedby");
    } finally {
      vi.useRealTimers();
    }
  });
});
