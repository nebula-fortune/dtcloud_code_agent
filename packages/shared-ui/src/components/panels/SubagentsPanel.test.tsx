import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  SubagentsPanel,
  type SubagentsTransport,
  type SubagentSnapshotView,
} from "./SubagentsPanel";
import { ToastContext } from "../Toast";

const RUNNING: SubagentSnapshotView = {
  id: "sub-1",
  kind: "inline_bg",
  role: "explore",
  status: "running",
  prompt: "survey code",
  result: null,
  tokens_prompt: null,
  tokens_completion: null,
  session_id: "sess-1",
};

const CROSS_DONE: SubagentSnapshotView = {
  id: "550e8400-e29b-41d4-a716-446655440000",
  kind: "cross_process",
  role: "reviewer",
  status: "done",
  prompt: "",
  result: null,
  tokens_prompt: 11,
  tokens_completion: 22,
  session_id: "sess-1",
  result_ref: "inbox/sess-1/done-sub-1.json",
};

function makeTransport(overrides: Partial<SubagentsTransport> = {}): SubagentsTransport {
  return {
    list: vi.fn().mockResolvedValue([RUNNING, CROSS_DONE]),
    cancel: vi.fn().mockResolvedValue(true),
    ...overrides,
  };
}

function renderPanel(transport: SubagentsTransport) {
  const toast = vi.fn();
  render(
    <ToastContext.Provider value={{ toast }}>
      <SubagentsPanel transport={transport} />
    </ToastContext.Provider>,
  );
  return { toast };
}

describe("SubagentsPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("加载快照并渲染角色/状态/用量", async () => {
    renderPanel(makeTransport());
    expect(await screen.findByText("explore")).toBeInTheDocument();
    expect(screen.getByText("reviewer")).toBeInTheDocument();
    expect(screen.getByText("cross")).toBeInTheDocument();
    expect(screen.getByText("11+22")).toBeInTheDocument();
    expect(screen.getByText("完成")).toBeInTheDocument();
  });

  it("运行中的条目可取消并重载", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    const cancelBtn = await screen.findByRole("button", {
      name: "取消子代理 sub-1",
    });
    fireEvent.click(cancelBtn);
    await waitFor(() => expect(transport.cancel).toHaveBeenCalledWith("sub-1"));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("终态条目不渲染取消按钮", async () => {
    renderPanel(makeTransport());
    await screen.findByText("reviewer");
    expect(
      screen.queryByRole("button", { name: /取消子代理 550e8400/ }),
    ).not.toBeInTheDocument();
  });

  it("空快照渲染空态", async () => {
    renderPanel(makeTransport({ list: vi.fn().mockResolvedValue([]) }));
    expect(await screen.findByText("暂无子代理运行")).toBeInTheDocument();
  });
});
