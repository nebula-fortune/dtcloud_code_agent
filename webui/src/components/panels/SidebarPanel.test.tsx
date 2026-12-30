import { fireEvent, render, screen, act } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SidebarPanel, PANELS_WITH_HEADER } from "./SidebarPanel";
import { SidebarSection } from "../layout/SidebarSection";
import { FileExplorerPanel } from "./FileExplorerPanel";

const mocks = vi.hoisted(() => ({
  fetchSkills: vi.fn(async () => [] as Array<{ name: string }>),
  fetchPlugins: vi.fn(async () => [] as Array<{ name: string }>),
  fetchTools: vi.fn(async () => [] as string[]),
  fetchProjectFiles: vi.fn(async () => [
    { name: "src", path: "src", is_dir: true },
    { name: "README.md", path: "README.md", is_dir: false },
  ]),
}));

vi.mock("../../lib/sidebarApi", () => ({
  fetchSkills: mocks.fetchSkills,
  fetchPlugins: mocks.fetchPlugins,
  fetchTools: mocks.fetchTools,
  fetchProjectFiles: mocks.fetchProjectFiles,
}));

// rules/memories 走共享面板 + HTTP transport 薄壳，这里以 transport mock 断言接线。
const httpRulesTransport = vi.hoisted(() => ({
  list: vi.fn(async () => [
    { name: "AGENTS", path: "/repo/AGENTS.md", source: "project" as const, content: "# rules" },
  ]),
  create: vi.fn(async () => {}),
  save: vi.fn(async () => {}),
  delete: vi.fn(async () => {}),
}));
const httpMemoriesTransport = vi.hoisted(() => ({
  list: vi.fn(async () => [{ key: "lang", value: "zh-CN" }]),
  set: vi.fn(async () => {}),
  delete: vi.fn(async () => {}),
}));
vi.mock("../../lib/panelApi", () => ({
  httpRulesTransport,
  httpMemoriesTransport,
}));

// 面板经 SidebarPanel lazy 加载，测试里用 findBy 等 chunk 就位。
describe("sidebar panels with shared PanelPrimitives", () => {
  afterEach(() => {
    vi.clearAllMocks();
    vi.useRealTimers();
  });

  it("renders the skills panel with a PanelHeader and shared empty state", async () => {
    render(<SidebarPanel panel="skills" />);
    expect(await screen.findByText("已加载技能")).toBeInTheDocument();
    expect(await screen.findByText("当前没有可用技能")).toBeInTheDocument();
    expect(mocks.fetchSkills).toHaveBeenCalledOnce();
  });

  it("renders the shared rules panel over the HTTP transport", async () => {
    render(<SidebarPanel panel="rules" />);
    // lazy chunk 首次加载在冷缓存/覆盖率插桩下可能超过默认 1000ms。
    expect(await screen.findByText("规则", {}, { timeout: 5000 })).toBeInTheDocument();
    // 首条规则自动选中：列表行与编辑卡标题各出现一次
    expect((await screen.findAllByText("AGENTS", {}, { timeout: 5000 })).length).toBeGreaterThanOrEqual(1);
    expect(httpRulesTransport.list).toHaveBeenCalled();
  });

  it("renders the shared memories panel over the HTTP transport", async () => {
    render(<SidebarPanel panel="memories" />);
    expect(await screen.findByText("记忆", {}, { timeout: 5000 })).toBeInTheDocument();
    expect(await screen.findByText("lang", {}, { timeout: 5000 })).toBeInTheDocument();
    expect(httpMemoriesTransport.list).toHaveBeenCalled();
  });

  it("renders the default branch through i18n instead of hardcoded English", () => {
    render(<SidebarPanel panel={"nope" as never} />);
    expect(screen.getByText("未知面板：nope")).toBeInTheDocument();
  });

  it("shows a tooltip with the full path on file rows", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    render(<FileExplorerPanel />);
    const fileButton = await screen.findByRole("button", { name: /README\.md/ });

    fireEvent.mouseOver(fileButton);
    act(() => {
      vi.advanceTimersByTime(350);
    });
    expect(screen.getByRole("tooltip")).toHaveTextContent("README.md");
    // 树布局不破：tooltip 包裹 span 撑满行宽
    const wrapper = fileButton.parentElement as HTMLElement;
    expect(wrapper.className).toContain("inline-flex");
    expect((wrapper.parentElement as HTMLElement).className).toContain("w-full");
  });

  it("PANELS_WITH_HEADER 登记了自带 PanelHeader 的面板（壳层双横条去重依据）", () => {
    // explorer/git/rules/memories/skills/mcp/tools 均使用 shared PanelHeader；
    // 新增此类面板若漏登记，壳层会画出双标题栏。在此钉住集合内容，
    // 道漏时测试提醒。
    expect([...PANELS_WITH_HEADER].sort()).toEqual([
      "automations",
      "explorer",
      "git",
      "mcp",
      "memories",
      "rules",
      "skills",
      "subagents",
      "tools",
    ]);
  });

  it("浮动关闭钮容器 pointer-events-none 时按钮必须恢复 pointer-events（否则桌面上点不到）", () => {
    render(
      <SidebarSection
        panel="rules"
        sessionId={null}
        sessionRefreshKey={0}
        onSelectSession={() => {}}
        onNewSession={() => {}}
        onInsertContext={() => {}}
        onClose={() => {}}
        onCurrentSessionDeleted={() => {}}
        confirm={async () => false}
      />,
    );
    const close = screen.getByRole("button", { name: /关闭|close/i });
    // 容器穿透 + 按钮恢复，两层 class 都要钉住
    expect(close.parentElement?.className).toContain("pointer-events-auto");
    expect(close.parentElement?.parentElement?.className).toContain("pointer-events-none");
  });
});
