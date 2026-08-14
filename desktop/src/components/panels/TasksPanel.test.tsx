import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TasksPanel } from "./TasksPanel";
import { onTaskEvent, tauriDeleteTask, tauriListTasks, tauriTaskCreate } from "../../lib/tauri";

vi.mock("../../lib/tauri", async (importOriginal) => ({
  // 保留真实实现（含 isTaskEventPayload 守卫），只 mock 与后端通信的函数
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  tauriTaskCreate: vi.fn(),
  tauriListTasks: vi.fn(),
  tauriDeleteTask: vi.fn(),
  onTaskEvent: vi.fn(),
}));

describe("TasksPanel pending actions", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriListTasks).mockResolvedValue([]);
    vi.mocked(onTaskEvent).mockResolvedValue(vi.fn());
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
