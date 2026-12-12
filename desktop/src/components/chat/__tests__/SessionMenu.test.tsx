import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SessionMenu, statusLabelKey } from "../SessionMenu";

// 可变桩：渲染测试需要控制「有哪些会话、各自运行态」。
const state = vi.hoisted(() => ({
  sessions: [] as Array<Record<string, unknown>>,
  runtime: [] as Array<Record<string, unknown>>,
  orphans: [] as Array<Record<string, unknown>>,
}));

vi.mock("../../../hooks/useSessions", () => ({
  useSessions: () => ({ sessions: state.sessions, loading: false, refresh: vi.fn(async () => {}) }),
}));

vi.mock("../../../lib/tauri", () => ({
  tauriSessionRuntimeList: vi.fn(async () => state.runtime),
  tauriSessionWorktreeCreate: vi.fn(async () => ({ session_id: "s1", path: "/tmp/wt", branch: "b" })),
  tauriSessionWorktreeRelease: vi.fn(async () => true),
  tauriSessionWorktreeOrphans: vi.fn(async () => state.orphans),
  tauriSessionWorktreePrune: vi.fn(async () => 1),
}));

const {
  tauriSessionRuntimeList,
  tauriSessionWorktreeCreate,
  tauriSessionWorktreePrune,
  tauriSessionWorktreeRelease,
} = await import("../../../lib/tauri");

const session = {
  id: "s1",
  task_summary: "第一个会话",
  updated_at: "2026-12-12 10:00:00",
  message_count: 3,
};

/** 打开会话菜单（触发器 → 等运行态拉完）。 */
async function openMenu() {
  render(<SessionMenu sessionId="s1" onSwitch={vi.fn()} onNew={vi.fn()} />);
  fireEvent.click(screen.getByTestId("session-menu-trigger"));
  await waitFor(() => expect(screen.getByTestId("session-worktree-actions")).toBeTruthy());
}

describe("statusLabelKey", () => {
  it("映射四种有信息量的运行态", () => {
    expect(statusLabelKey("running")).toBe("chat.sessions.status.running");
    expect(statusLabelKey("queued")).toBe("chat.sessions.status.queued");
    expect(statusLabelKey("done")).toBe("chat.sessions.status.done");
    expect(statusLabelKey("failed")).toBe("chat.sessions.status.failed");
  });

  it("idle 与未知状态不显示徽标", () => {
    expect(statusLabelKey("idle")).toBeNull();
    expect(statusLabelKey(undefined)).toBeNull();
    expect(statusLabelKey("something-else")).toBeNull();
  });
});

describe("SessionMenu 工作区开关", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    state.sessions = [session];
    state.runtime = [];
    // 必须复位：否则上一个用例留下的孤儿会污染「没有孤儿时」的断言。
    state.orphans = [];
  });

  it("没有 worktree 时提供「在独立工作区中运行」并调用创建接口", async () => {
    await openMenu();

    fireEvent.click(screen.getByTestId("worktree-create"));
    await waitFor(() => expect(tauriSessionWorktreeCreate).toHaveBeenCalledWith("s1"));
    // 建完要刷新状态，否则界面停在旧状态。
    await waitFor(() => expect(tauriSessionRuntimeList).toHaveBeenCalled());
  });

  it("已有 worktree 时显示分支名，并能选择保留或删除", async () => {
    state.runtime = [
      { session_id: "s1", status: "done", elapsed_secs: null, worktree_branch: "dtcloud/abc", worktree_path: "/tmp/wt" },
    ];
    await openMenu();

    // 分支名徽标
    expect(screen.getByTestId("session-worktree").textContent).toContain("dtcloud/abc");
    // 有 worktree 时不再显示「创建」
    expect(screen.queryByTestId("worktree-create")).toBeNull();

    fireEvent.click(screen.getByTestId("worktree-keep"));
    await waitFor(() => expect(tauriSessionWorktreeRelease).toHaveBeenCalledWith("s1", false));

    fireEvent.click(screen.getByTestId("worktree-discard"));
    await waitFor(() => expect(tauriSessionWorktreeRelease).toHaveBeenCalledWith("s1", true));
  });

  it("运行态里带状态时渲染对应徽标", async () => {
    state.runtime = [{ session_id: "s1", status: "running", elapsed_secs: 3 }];
    await openMenu();

    expect(screen.getByTestId("session-status").getAttribute("data-status")).toBe("running");
  });

  it("有孤儿工作区时显示数量并支持一键清理", async () => {
    state.orphans = [{ path: "/tmp/orphan-a", branch: "dtcloud/old-1" }];
    await openMenu();

    expect(screen.getByTestId("worktree-orphans")).toBeTruthy();
    fireEvent.click(screen.getByTestId("worktree-prune"));
    await waitFor(() => expect(tauriSessionWorktreePrune).toHaveBeenCalled());
  });

  it("没有孤儿时不显示清理入口", async () => {
    await openMenu();
    expect(screen.queryByTestId("worktree-orphans")).toBeNull();
  });
});
