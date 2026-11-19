import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
  chatProps: {} as {
    onOpenChangeView?: (view: "git" | "diff" | "review", files: string[]) => void;
  },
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
vi.mock("./components/panels/SidebarPanel", () => ({ SidebarPanel: () => <div>panel</div>, PANELS_WITH_HEADER: new Set(["explorer", "git", "rules", "memories", "skills", "mcp", "tools"]) }));
vi.mock("./components/chat/ChatPanel", () => ({
  ChatPanel: (props: { onOpenChangeView?: (view: "git" | "diff" | "review", files: string[]) => void }) => {
    mocks.chatProps = props;
    return <div>chat</div>;
  },
}));
vi.mock("./components/layout/BottomPanel", () => ({
  BottomPanel: ({
    activeTab,
    changeViewFiles,
    onSelect,
  }: {
    activeTab: string;
    changeViewFiles: string[];
    onSelect: (tab: "diff" | "review") => void;
  }) => (
    <div data-testid="bottom-panel" data-tab={activeTab}>
      {changeViewFiles.join(",")}
      <button onClick={() => onSelect("review")}>select review</button>
    </div>
  ),
}));
vi.mock("./components/layout/CommandPalette", () => ({
  CommandPalette: ({ onClose }: { onClose: () => void }) => <button onClick={onClose}>close palette</button>,
}));

function readSidebarMode(): string | undefined {
  return JSON.parse(localStorage.getItem(SIDEBAR_STORAGE_KEY) ?? "{}").mode;
}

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
    expect(readSidebarMode()).toBe("compact");
    // 主题/新建会话用 mod+alt 组合：裸 Ctrl+T/N 是浏览器保留键拦不到。
    fireEvent.keyDown(window, { key: "t", ctrlKey: true, altKey: true });
    expect(mocks.toggleTheme).toHaveBeenCalledOnce();
    fireEvent.keyDown(window, { key: "n", ctrlKey: true, altKey: true });
    await waitFor(() => expect(mocks.startNew).toHaveBeenCalledOnce());

    fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    // 命令面板已懒加载：首开等待 chunk 就位。
    expect(await screen.findByRole("button", { name: "close palette" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: "close palette" })).not.toBeInTheDocument();
  });

  it("cycles the sidebar full → compact → hidden → full with Ctrl+B", async () => {
    render(<App />);
    await screen.findByText("chat");

    expect(readSidebarMode()).toBe("full");
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(readSidebarMode()).toBe("compact");
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(readSidebarMode()).toBe("hidden");
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(readSidebarMode()).toBe("full");
  });

  it("Escape closes the palette first and only then collapses the sidebar", async () => {
    render(<App />);
    await screen.findByText("chat");

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    expect(await screen.findByRole("button", { name: "close palette" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: "close palette" })).not.toBeInTheDocument();
    // 模态优先：关面板时绝不动侧栏。
    expect(readSidebarMode()).toBe("full");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(readSidebarMode()).toBe("compact");
  });

  it("opens the sessions panel from the search shortcut", async () => {
    render(<App />);
    await screen.findByText("chat");

    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(readSidebarMode()).toBe("compact");
    fireEvent.keyDown(window, { key: "f", ctrlKey: true, shiftKey: true });
    // 收起态也直接展开到会话面板（openPanel 语义，不 toggle）。
    expect(readSidebarMode()).toBe("full");
    // 会话列表懒加载：等 chunk/悬空 fallback 切换后再断言面板内容。
    expect(await screen.findByText("sessions")).toBeInTheDocument();
  });

  it("Ctrl+P toggles the command palette", async () => {
    render(<App />);
    await screen.findByText("chat");

    fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    expect(await screen.findByRole("button", { name: "close palette" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    expect(screen.queryByRole("button", { name: "close palette" })).not.toBeInTheDocument();
  });

  it("routes change views: diff/review to bottom tabs with file scope, git to the sidebar", async () => {
    render(<App />);
    await screen.findByText("chat");

    act(() => mocks.chatProps.onOpenChangeView?.("diff", ["src/a.ts"]));
    const bottom = await screen.findByTestId("bottom-panel");
    expect(bottom).toHaveAttribute("data-tab", "diff");
    expect(bottom).toHaveTextContent("src/a.ts");

    // 手动选 tab：清掉上一轮文件 scope 并切换 tab；再点已激活 tab 收起。
    fireEvent.click(screen.getByRole("button", { name: "select review" }));
    expect(screen.getByTestId("bottom-panel")).toHaveAttribute("data-tab", "review");
    expect(screen.getByTestId("bottom-panel")).not.toHaveTextContent("src/a.ts");
    fireEvent.click(screen.getByRole("button", { name: "select review" }));
    expect(screen.queryByTestId("bottom-panel")).not.toBeInTheDocument();

    // "提交记录"入口：侧栏无条件展开到 Git 面板。
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(readSidebarMode()).toBe("compact");
    act(() => mocks.chatProps.onOpenChangeView?.("git", []));
    expect(readSidebarMode()).toBe("full");
    // git 面板自带 PanelHeader（双横条去重），壳层不再画标题——断言面板本体挂载
    expect(screen.getByRole("complementary", { name: "侧边栏" })).toHaveTextContent("panel");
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
