import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ActivityBar } from "./ActivityBar";

describe("ActivityBar", () => {
  it("provides direct mobile access to chat, files, sessions and more", () => {
    const onPanelClick = vi.fn();
    const onChatClick = vi.fn();
    render(<ActivityBar activePanel={null} onPanelClick={onPanelClick} onChatClick={onChatClick} />);

    const mobileNav = screen.getByRole("navigation", { name: "主要导航" });
    expect(mobileNav).toHaveTextContent("对话");
    expect(mobileNav).toHaveTextContent("文件");
    expect(mobileNav).toHaveTextContent("会话");
    expect(mobileNav).toHaveTextContent("更多");

    const chatButtons = screen.getAllByRole("button", { name: "对话" });
    const fileButtons = screen.getAllByRole("button", { name: "文件" });
    fireEvent.click(chatButtons[chatButtons.length - 1]);
    fireEvent.click(fileButtons[fileButtons.length - 1]);
    expect(onChatClick).toHaveBeenCalledOnce();
    expect(onPanelClick).toHaveBeenCalledWith("explorer");
  });

  it("clears the active vertical indicator when the sidebar enters compact mode", () => {
    const onPanelClick = vi.fn();
    const onChatClick = vi.fn();
    const { rerender } = render(
      <ActivityBar activePanel="explorer" onPanelClick={onPanelClick} onChatClick={onChatClick} />
    );

    const explorerButton = screen.getAllByRole("button", { name: "文件" })[0];
    expect(explorerButton.querySelector("span")).not.toBeNull();

    rerender(<ActivityBar activePanel={null} onPanelClick={onPanelClick} onChatClick={onChatClick} />);
    expect(explorerButton.querySelector("span")).toBeNull();
  });
});
