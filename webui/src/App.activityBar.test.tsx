import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";

// 与 App.test.tsx 相同的桩，但不 mock ActivityBar——本文件验证真实活动栏
// 在面板切换时不会被 key 强制重建（键盘焦点必须保留）。
const mocks = vi.hoisted(() => ({
  toggleTheme: vi.fn(),
  startNew: vi.fn(async () => true),
  setSession: vi.fn(),
  retryNow: vi.fn(),
  fetchMode: vi.fn(async () => "build" as const),
  setMode: vi.fn(async (_id: string, mode: "build" | "plan") => mode),
}));

vi.mock("@dtcloud/shared-ui/hooks/useTheme", () => ({
  useTheme: () => ({ theme: "dark", toggleTheme: mocks.toggleTheme }),
}));
vi.mock("./hooks/useSession", () => ({
  useSession: () => ({
    sessionId: "session-1",
    error: null,
    connectionState: "connected",
    startNew: mocks.startNew,
    setSession: mocks.setSession,
    retryNow: mocks.retryNow,
  }),
}));
vi.mock("./lib/api", () => ({ fetchMode: mocks.fetchMode, setMode: mocks.setMode }));
vi.mock("./components/layout/TitleBar", () => ({ TitleBar: () => <header>title</header> }));
vi.mock("./components/layout/StatusBar", () => ({ StatusBar: () => <footer>status</footer> }));
vi.mock("./components/chat/SessionList", () => ({ SessionList: () => <div>sessions</div> }));
vi.mock("./components/panels/SidebarPanel", () => ({ SidebarPanel: () => <div>panel</div> }));
vi.mock("./components/chat/ChatPanel", () => ({ ChatPanel: () => <div>chat</div> }));

describe("App sidebar remount", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: false } as MediaQueryList);
  });

  it("keeps keyboard focus on the activity bar when switching panels", () => {
    render(<App />);

    // 桌面活动栏按钮带 aria-pressed；与移动底栏的同名按钮区分开。
    const sessionsButton = screen
      .getAllByRole("button", { name: "会话" })
      .find((button) => button.hasAttribute("aria-pressed"));
    if (!sessionsButton) throw new Error("desktop activity bar button not found");
    const sidebar = screen.getByRole("complementary", { name: "侧边栏" });

    sessionsButton.focus();
    fireEvent.click(sessionsButton);

    // 切换面板后活动栏与侧栏均为原 DOM 节点：无 key 重建，焦点不丢失。
    expect(screen.getAllByRole("button", { name: "会话" })
      .find((button) => button.hasAttribute("aria-pressed"))).toBe(sessionsButton);
    expect(document.activeElement).toBe(sessionsButton);
    expect(screen.getByRole("complementary", { name: "侧边栏" })).toBe(sidebar);
    expect(sessionsButton).toHaveAttribute("aria-pressed", "true");
  });
});
