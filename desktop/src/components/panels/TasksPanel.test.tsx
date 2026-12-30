import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TasksPanel } from "./TasksPanel";
import {
  onSubagentEvent,
  onTaskEvent,
  tauriDeleteTask,
  tauriListTasks,
  tauriSubagentCancel,
  tauriSubagentsList,
  tauriTaskCreate,
} from "../../lib/tauri";

vi.mock("../../lib/tauri", async (importOriginal) => ({
  // 保留真实实现（含 isTaskEventPayload/isSubagentEventPayload 守卫），只
  // mock 与后端通信的函数
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  tauriTaskCreate: vi.fn(),
  tauriListTasks: vi.fn(),
  tauriDeleteTask: vi.fn(),
  tauriSubagentsList: vi.fn(),
  tauriSubagentCancel: vi.fn(),
  onTaskEvent: vi.fn(),
  onSubagentEvent: vi.fn(),
}));

describe("TasksPanel pending actions", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriListTasks).mockResolvedValue([]);
    vi.mocked(onTaskEvent).mockResolvedValue(vi.fn());
    // 15.3b 起 TasksPanel 也注册 subagent-event 监听与快照轮询——
    // 不铺 mock 会在组件 effect 里 .then 到 undefined、setSubagents
    // 拿到 undefined。
    vi.mocked(onSubagentEvent).mockResolvedValue(vi.fn());
    vi.mocked(tauriSubagentsList).mockResolvedValue([]);
  });

  it("prevents duplicate task creation", async () => {
    let resolveCreate: ((id: string) => void) | undefined;
    vi.mocked(tauriTaskCreate).mockReturnValue(new Promise((resolve) => { resolveCreate = resolve; }));
    render(<TasksPanel />);
    const title = screen.getByPlaceholderText("tasks.titlePlaceholder");

    fireEvent.change(title, { target: { value: "Run checks" } });
    const create = screen.getByRole("button", { name: "tasks.createTask" });
    fireEvent.click(create);
    fireEvent.click(create);

    expect(tauriTaskCreate).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "tasks.creating" })).toBeDisabled();

    await act(async () => { resolveCreate?.("task-1"); });
    await waitFor(() => expect(title).toHaveValue(""));
  });

  it("prevents duplicate deletion of the same task", async () => {
    let resolveDelete: (() => void) | undefined;
    vi.mocked(tauriListTasks).mockResolvedValue([{ id: "task-1", title: "Run checks", status: "queued" }]);
    vi.mocked(tauriDeleteTask).mockReturnValue(new Promise((resolve) => { resolveDelete = resolve; }));
    render(<TasksPanel />);
    const remove = await screen.findByRole("button", { name: "tasks.delete" });

    fireEvent.click(remove);
    fireEvent.click(screen.getByRole("button", { name: "common.delete" }));
    await waitFor(() => {
      expect(tauriDeleteTask).toHaveBeenCalledTimes(1);
      expect(remove).toBeDisabled();
    });
    fireEvent.click(remove);
    expect(tauriDeleteTask).toHaveBeenCalledTimes(1);

    await act(async () => { resolveDelete?.(); });
    await waitFor(() => expect(remove).toBeEnabled());
  });

  it("renders localized task status labels", async () => {
    vi.mocked(tauriListTasks).mockResolvedValue([
      { id: "queued", title: "Queued task", status: "queued" },
      { id: "running", title: "Running task", status: "running" },
      { id: "done", title: "Done task", status: "done" },
      { id: "error", title: "Failed task", status: "error" },
    ]);

    render(<TasksPanel />);

    expect(await screen.findByText("tasks.status.queued")).toBeInTheDocument();
    expect(screen.getByText("tasks.status.running")).toBeInTheDocument();
    expect(screen.getByText("tasks.status.done")).toBeInTheDocument();
    expect(screen.getByText("tasks.status.error")).toBeInTheDocument();
  });

  it("submits task creation as a form", async () => {
    vi.mocked(tauriTaskCreate).mockResolvedValue("task-1");
    render(<TasksPanel />);
    const title = screen.getByPlaceholderText("tasks.titlePlaceholder");
    const prompt = screen.getByPlaceholderText("tasks.promptPlaceholder");

    fireEvent.change(title, { target: { value: "Keyboard task" } });
    fireEvent.change(prompt, { target: { value: "Run from Enter" } });
    fireEvent.submit(title.closest("form")!);

    await waitFor(() => {
      expect(tauriTaskCreate).toHaveBeenCalledWith("Keyboard task", "Run from Enter");
      expect(title).toHaveValue("");
    });
  });

  it("ignores malformed task events with a warning and applies valid ones", async () => {
    vi.mocked(tauriListTasks).mockResolvedValue([{ id: "task-1", title: "Run checks", status: "queued" }]);
    let handler: ((event: unknown) => void) | undefined;
    vi.mocked(onTaskEvent).mockImplementation((h) => {
      handler = h;
      return Promise.resolve(vi.fn());
    });
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});

    render(<TasksPanel />);
    await screen.findByText("Run checks");

    // 缺 id/status 的负载：记录 warn 并忽略，不静默吞掉也不崩溃
    act(() => { handler?.({ event_type: "progress" }); });
    expect(warn).toHaveBeenCalledTimes(1);
    expect(screen.getByText("tasks.status.queued")).toBeInTheDocument();

    act(() => { handler?.({ event_type: "progress", id: "task-1", status: "running" }); });
    expect(screen.getByText("tasks.status.running")).toBeInTheDocument();

    warn.mockRestore();
  });
});

// 15.3b：子代理运行态区（快照聚合 + 取消 + 事件终态收敛）
describe("TasksPanel 子代理区", () => {
  const RUNNING = {
    id: "sub-run-1",
    kind: "inline_bg",
    role: "explore",
    status: "running",
    prompt: "survey",
    result: null,
    tokens_prompt: 3,
    tokens_completion: 5,
    started_at: null,
    finished_at: null,
    result_ref: null,
  };
  const DONE = {
    id: "550e8400-e29b-41d4-a716-446655440000",
    kind: "cross_process",
    role: "reviewer",
    status: "done",
    prompt: "",
    result: "out",
    tokens_prompt: 11,
    tokens_completion: 22,
    started_at: null,
    finished_at: null,
    result_ref: "inbox/x/done-1.json",
  };

  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriListTasks).mockResolvedValue([]);
    vi.mocked(tauriSubagentsList).mockResolvedValue([RUNNING, DONE]);
    vi.mocked(onTaskEvent).mockResolvedValue(vi.fn());
    vi.mocked(onSubagentEvent).mockResolvedValue(vi.fn());
  });

  it("渲染子代理行（角色/状态/用量）且任务空态被抑制", async () => {
    render(<TasksPanel />);
    expect(await screen.findByText("explore")).toBeInTheDocument();
    expect(screen.getByText("reviewer")).toBeInTheDocument();
    expect(screen.getByText("11+22")).toBeInTheDocument();
    expect(screen.queryByText("tasks.empty")).not.toBeInTheDocument();
  });

  it("仅 running/pending 有取消按钮，点击调 tauriSubagentCancel", async () => {
    render(<TasksPanel />);
    const cancel = await screen.findByRole("button", { name: "tasks.subagents.cancel" });
    fireEvent.click(cancel);
    await waitFor(() => expect(tauriSubagentCancel).toHaveBeenCalledWith("sub-run-1"));
    expect(screen.queryByRole("button", { name: /550e8400/ })).not.toBeInTheDocument();
  });

  it("subagent 终态事件触发快照重载，text 增量不触发", async () => {
    render(<TasksPanel />);
    await screen.findByText("explore");
    const handler = vi.mocked(onSubagentEvent).mock.calls[0]?.[0] as
      | ((payload: unknown) => void)
      | undefined;
    expect(handler).toBeTypeOf("function");
    vi.mocked(tauriSubagentsList).mockClear();
    act(() => { handler?.({ event_type: "done", id: "sub-run-1" }); });
    await waitFor(() => expect(tauriSubagentsList).toHaveBeenCalled());
    vi.mocked(tauriSubagentsList).mockClear();
    act(() => { handler?.({ event_type: "text", id: "sub-run-1", data: "x" }); });
    expect(tauriSubagentsList).not.toHaveBeenCalled();
  });
});
