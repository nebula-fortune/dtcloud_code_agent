import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SIDEBAR_STORAGE_KEY } from "./lib/sidebarState";
import { App } from "./App";

const mocks = vi.hoisted(() => ({
  toggleTheme: vi.fn(),
  startNew: vi.fn(async () => true),
  setSession: vi.fn(),
  retryNow: vi.fn(),
  fetchMode: vi.fn(async () => "build" as const),
  setMode: vi.fn(async (_id: string, mode: "build" | "plan") => mode),
  session: {
    sessionId: "session-1" as string | null,
    error: null as string | null,
    connectionState: "connected" as "connected" | "connecting" | "disconnected",
  },
}));

vi.mock("@dtcloud/shared-ui/hooks/useTheme", () => ({
  useTheme: () => ({ theme: "dark", toggleTheme: mocks.toggleTheme }),
}));
vi.mock("./hooks/useSession", () => ({
  useSession: () => ({
    ...mocks.session,
    startNew: mocks.startNew,
    setSession: mocks.setSession,
    retryNow: mocks.retryNow,
  }),
}));
vi.mock("./lib/api", () => ({ fetchMode: mocks.fetchMode, setMode: mocks.setMode }));
vi.mock("./components/layout/TitleBar", () => ({
  TitleBar: ({ onModeChange }: { onModeChange: (mode: "plan") => void }) => (
    <button onClick={() => void onModeChange("plan")}>change mode</button>
  ),
}));
vi.mock("./components/layout/ActivityBar", () => ({ ActivityBar: () => <nav>activity</nav> }));
vi.mock("./components/layout/StatusBar", () => ({ StatusBar: () => <footer>status</footer> }));
vi.mock("./components/chat/SessionList", () => ({ SessionList: () => <div>sessions</div> }));
vi.mock("./components/panels/SidebarPanel", () => ({ SidebarPanel: () => <div>panel</div> }));
vi.mock("./components/chat/ChatPanel", () => ({ ChatPanel: () => <div>chat</div> }));
vi.mock("./components/layout/CommandPalette", () => ({
  CommandPalette: ({ onClose }: { onClose: () => void }) => <button onClick={onClose}>close palette</button>,
}));

describe("App", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    mocks.session.sessionId = "session-1";
    mocks.session.error = null;
    mocks.session.connectionState = "connected";
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: false } as MediaQueryList);
  });

  it("coordinates global shortcuts and persists the sidebar", async () => {
    render(<App />);
    await screen.findByText("chat");

    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(JSON.parse(localStorage.getItem(SIDEBAR_STORAGE_KEY) ?? "{}").mode).toBe("compact");
    fireEvent.keyDown(window, { key: "t", ctrlKey: true });
    expect(mocks.toggleTheme).toHaveBeenCalledOnce();
    fireEvent.keyDown(window, { key: "n", ctrlKey: true });
    await waitFor(() => expect(mocks.startNew).toHaveBeenCalledOnce());

    fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    expect(screen.getByRole("button", { name: "close palette" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: "close palette" })).not.toBeInTheDocument();
  });

  it("keeps the previous mode and surfaces a toast when fetchMode fails", async () => {
    mocks.fetchMode.mockRejectedValueOnce(new Error("network down"));
    render(<App />);

    // 拉取失败不再静默：保留现有 mode 状态并提示用户。
    expect(await screen.findByRole("alert")).toHaveTextContent("获取会话模式失败");
  });

  it("exposes connection recovery and mode failures", async () => {
    mocks.session.connectionState = "disconnected";
    mocks.session.error = "service unavailable";
    mocks.setMode.mockRejectedValueOnce(new Error("mode update failed"));
    render(<App />);

    expect(screen.getByRole("status")).toHaveTextContent("service unavailable");
    fireEvent.click(screen.getByRole("button", { name: "立即重试" }));
    expect(mocks.retryNow).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: "change mode" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("mode update failed");
    fireEvent.click(screen.getByRole("button", { name: "关闭提示" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
