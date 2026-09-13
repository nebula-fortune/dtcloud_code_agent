import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { SettingsLayout, type SettingsSection } from "./SettingsLayout";

const sections: readonly SettingsSection[] = [
  { id: "general", labelKey: "officialAccount.tier", render: () => <div>通用内容</div> },
  { id: "account", labelKey: "officialAccount.title", render: () => <div>账号内容</div> },
];

describe("SettingsLayout", () => {
  it("flat 模式按注册顺序渲染全部 section，不渲染导航", () => {
    render(<SettingsLayout sections={sections} mode="flat" titleKey="officialAccount.title" />);
    expect(screen.getByText("通用内容")).toBeInTheDocument();
    expect(screen.getByText("账号内容")).toBeInTheDocument();
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "公众号 · 提升每日额度" })).toBeInTheDocument();
  });

  it("flat 模式为默认模式", () => {
    render(<SettingsLayout sections={sections} />);
    expect(screen.getByText("通用内容")).toBeInTheDocument();
    expect(screen.getByText("账号内容")).toBeInTheDocument();
  });

  it("sections 模式默认显示第一个 section，点击导航切换", () => {
    render(<SettingsLayout sections={sections} mode="sections" titleKey="officialAccount.title" />);
    expect(screen.getByText("通用内容")).toBeInTheDocument();
    expect(screen.queryByText("账号内容")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "公众号 · 提升每日额度" }));
    expect(screen.queryByText("通用内容")).not.toBeInTheDocument();
    expect(screen.getByText("账号内容")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "公众号 · 提升每日额度" })).toHaveAttribute("aria-current", "true");
  });
});
