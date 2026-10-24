import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  AutomationsPanel,
  type AutomationsTransport,
  type AutomationRecord,
  type AutomationRunRecord,
} from "./AutomationsPanel";
import { ToastContext } from "../Toast";

const ITEM: AutomationRecord = {
  id: "auto-1",
  name: "每日晨报",
  cron: "0 9 * * *",
  prompt: "汇总昨日会话要点",
  session_policy: "shared",
  mode_preset: "plan",
  enabled: true,
  created_at: "2026-10-24T00:00:00+00:00",
  last_fired_at: null,
  next_run_at: "2026-10-25T01:00:00+00:00",
  missed_policy: "run_once",
};

const RUNS: AutomationRunRecord[] = [
  {
    id: "run-1",
    automation_id: "auto-1",
    fired_at: "2026-10-24T01:00:00+00:00",
    started_at: "2026-10-24T01:00:01+00:00",
    finished_at: "2026-10-24T01:02:00+00:00",
    status: "done",
    session_id: "automation-auto-1",
    task_id: null,
    error: null,
    missed_count: 3,
    denied_count: 2,
  },
  {
    id: "run-2",
    automation_id: "auto-1",
    fired_at: "2026-10-23T01:00:00+00:00",
    started_at: null,
    finished_at: "2026-10-23T01:00:00+00:00",
    status: "skipped",
    session_id: null,
    task_id: null,
    error: "missed: 2 skipped by missed_policy=skip",
    missed_count: 2,
    denied_count: 0,
  },
];

function makeTransport(overrides: Partial<AutomationsTransport> = {}): AutomationsTransport {
  return {
    list: vi.fn().mockResolvedValue([ITEM]),
    create: vi.fn().mockResolvedValue(ITEM),
    patch: vi.fn().mockResolvedValue({ ...ITEM, enabled: false }),
    remove: vi.fn().mockResolvedValue(undefined),
    runs: vi.fn().mockResolvedValue(RUNS),
    ...overrides,
  };
}

function renderPanel(transport: AutomationsTransport) {
  const toast = vi.fn();
  render(
    <ToastContext.Provider value={{ toast }}>
      <AutomationsPanel transport={transport} />
    </ToastContext.Provider>,
  );
  return { toast };
}

describe("AutomationsPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("loads automations and renders definition summary", async () => {
    renderPanel(makeTransport());
    expect(await screen.findByText("每日晨报")).toBeInTheDocument();
    expect(screen.getByText("0 9 * * *")).toBeInTheDocument();
    expect(screen.getByText(/下次触发/)).toBeInTheDocument();
    expect(screen.getByText(/合并补跑/)).toBeInTheDocument();
  });

  it("toggles enabled via patch and reloads", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    await screen.findByText("每日晨报");
    fireEvent.click(screen.getByRole("button", { name: "停用" }));
    await waitFor(() => expect(transport.patch).toHaveBeenCalledWith("auto-1", { enabled: false }));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("deletes only after window.confirm; cancel keeps the row", async () => {
    const transport = makeTransport();
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    renderPanel(transport);
    await screen.findByText("每日晨报");
    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    await waitFor(() => expect(confirm).toHaveBeenCalled());
    expect(transport.remove).not.toHaveBeenCalled();

    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    await waitFor(() => expect(transport.remove).toHaveBeenCalledWith("auto-1"));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("creates an automation from the form and reloads", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    await screen.findByText("每日晨报");

    fireEvent.click(screen.getByRole("button", { name: "新建" }));
    fireEvent.change(screen.getByPlaceholderText("名称"), { target: { value: "周报" } });
    fireEvent.change(screen.getByPlaceholderText(/cron 表达式/), { target: { value: "0 9 * * 1" } });
    fireEvent.change(screen.getByPlaceholderText(/任务描述/), { target: { value: "汇总本周" } });
    fireEvent.click(screen.getByRole("button", { name: "创建" }));

    await waitFor(() =>
      expect(transport.create).toHaveBeenCalledWith({
        name: "周报",
        cron: "0 9 * * 1",
        prompt: "汇总本周",
        missed_policy: "run_once",
      }),
    );
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("expands run history with missed/denied counters", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    await screen.findByText("每日晨报");
    fireEvent.click(screen.getByRole("button", { name: "查看执行历史" }));

    expect(await screen.findByText("done")).toBeInTheDocument();
    expect(screen.getByText("skipped")).toBeInTheDocument();
    expect(screen.getByText(/missed:3 denied:2/)).toBeInTheDocument();
    expect(screen.getByText(/missed: 2 skipped by missed_policy=skip/)).toBeInTheDocument();
    expect(transport.runs).toHaveBeenCalledWith("auto-1", 20);
  });

  it("shows the empty state when the daemon has no automations", async () => {
    renderPanel(makeTransport({ list: vi.fn().mockResolvedValue([]) }));
    expect(await screen.findByText(/暂无定时任务/)).toBeInTheDocument();
  });
});
