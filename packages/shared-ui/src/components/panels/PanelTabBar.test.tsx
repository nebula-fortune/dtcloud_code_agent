import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PanelTabBar } from "./PanelTabBar";

const TABS = [
  { id: "terminal", label: "终端" },
  { id: "diff", label: "变更" },
  { id: "review", label: "审查" },
] as const;

function renderBar(props: Partial<Parameters<typeof PanelTabBar>[0]> = {}) {
  const onSelect = vi.fn();
  const view = render(
    <PanelTabBar
      tabs={TABS}
      activeTab="terminal"
      onSelect={onSelect}
      ariaLabel="面板工具"
      panelId="test-bottom-panel"
      closeLabel="关闭面板"
      onClose={vi.fn()}
      {...props}
    />,
  );
  return { onSelect, ...view };
}

describe("PanelTabBar", () => {
  it("exposes tab semantics with roving tabindex and aria-controls", () => {
    renderBar();
    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((tab) => tab.getAttribute("aria-selected"))).toEqual(["true", "false", "false"]);
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1]);
    for (const tab of tabs) {
      expect(tab).toHaveAttribute("aria-controls", "test-bottom-panel");
    }
  });

  it("activates the neighbor tab on arrow keys and moves focus", () => {
    const { onSelect } = renderBar();
    const tabs = screen.getAllByRole("tab");
    const active = tabs[0]!;
    active.focus();
    fireEvent.keyDown(active, { key: "ArrowRight" });
    expect(onSelect).toHaveBeenCalledWith("diff");
    fireEvent.keyDown(active, { key: "ArrowLeft" });
    // 从第一个 tab 左移应环绕到最后一个
    expect(onSelect).toHaveBeenCalledWith("review");
  });

  it("supports Home/End jumps", () => {
    const { onSelect } = renderBar();
    const active = screen.getAllByRole("tab")[0]!;
    fireEvent.keyDown(active, { key: "End" });
    expect(onSelect).toHaveBeenCalledWith("review");
    fireEvent.keyDown(active, { key: "Home" });
    expect(onSelect).toHaveBeenCalledWith("terminal");
  });

  it("routes clicks through onTabClick and keyboard through onSelect", () => {
    const onSelect = vi.fn();
    const onTabClick = vi.fn();
    render(
      <PanelTabBar
        tabs={TABS}
        activeTab="terminal"
        onSelect={onSelect}
        onTabClick={onTabClick}
        ariaLabel="面板工具"
        panelId="test-bottom-panel"
      />,
    );
    const tabs = screen.getAllByRole("tab");
    fireEvent.click(tabs[1]!);
    expect(onTabClick).toHaveBeenCalledWith("diff");
    expect(onSelect).not.toHaveBeenCalled();
    // 键盘导航始终走 onSelect（即使目标是已激活 tab）
    fireEvent.keyDown(tabs[0]!, { key: "Home" });
    expect(onSelect).toHaveBeenCalledWith("terminal");
  });

  it("renders a close button with an accessible name when requested", () => {
    renderBar();
    expect(screen.getByRole("button", { name: "关闭面板" })).toBeInTheDocument();
  });

  it("keeps the first tab reachable when no tab is active", () => {
    renderBar({ activeTab: null });
    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1]);
  });
});
