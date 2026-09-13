import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MemoriesPanel, type MemoriesTransport, type MemoryEntry } from "./MemoriesPanel";
import { ToastContext } from "../Toast";

const ENTRIES: MemoryEntry[] = [
  { key: "project.style", value: "use tabs" },
  { key: "user.name", value: "nebula" },
];

function makeTransport(overrides: Partial<MemoriesTransport> = {}): MemoriesTransport {
  return {
    list: vi.fn().mockResolvedValue(ENTRIES),
    set: vi.fn().mockResolvedValue(undefined),
    delete: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

function renderPanel(transport: MemoriesTransport) {
  const toast = vi.fn();
  render(
    <ToastContext.Provider value={{ toast }}>
      <MemoriesPanel transport={transport} />
    </ToastContext.Provider>,
  );
  return { toast };
}

describe("MemoriesPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("loads entries and filters by key/value substring", async () => {
    renderPanel(makeTransport());
    expect(await screen.findByText("project.style")).toBeInTheDocument();
    expect(screen.getByText("user.name")).toBeInTheDocument();

    fireEvent.change(screen.getByRole("textbox", { name: "搜索记忆..." }), { target: { value: "nebula" } });
    expect(screen.queryByText("project.style")).not.toBeInTheDocument();
    expect(screen.getByText("user.name")).toBeInTheDocument();

    fireEvent.change(screen.getByRole("textbox", { name: "搜索记忆..." }), { target: { value: "zzz" } });
    expect(screen.getByText("没有匹配的记忆")).toBeInTheDocument();
  });

  it("adds an entry via the create form and reloads", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    await screen.findByText("project.style");

    fireEvent.click(screen.getByRole("button", { name: "+ 新增" }));
    fireEvent.change(screen.getByPlaceholderText("键"), { target: { value: "user.lang" } });
    fireEvent.change(screen.getByPlaceholderText("值"), { target: { value: "zh-CN" } });
    fireEvent.click(screen.getByRole("button", { name: "添加" }));

    await waitFor(() => expect(transport.set).toHaveBeenCalledWith("user.lang", "zh-CN"));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("edits an entry inline and saves", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    const entry = await screen.findByText("project.style");
    const group = entry.closest(".group") as HTMLElement;

    // 进入编辑态（aria-label="保存" 的齿轮按钮）；保存按钮也在同组内
    fireEvent.click(within(group).getByRole("button", { name: "保存" }));
    const editor = within(group).getByRole("textbox");
    fireEvent.change(editor, { target: { value: "use spaces" } });
    fireEvent.click(within(group).getByRole("button", { name: "保存" }));

    await waitFor(() => expect(transport.set).toHaveBeenCalledWith("project.style", "use spaces"));
    // 退出编辑态
    await waitFor(() => expect(within(group).queryByRole("textbox")).not.toBeInTheDocument());
  });

  it("deletes an entry after confirmation", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    const entry = await screen.findByText("user.name");

    fireEvent.click(within(entry.closest(".group") as HTMLElement).getByRole("button", { name: "删除" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("确定删除\"user.name\"？");
    fireEvent.click(within(dialog).getByRole("button", { name: "删除" }));

    await waitFor(() => expect(transport.delete).toHaveBeenCalledWith("user.name"));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("shows the empty state and surfaces failures as error toast", async () => {
    renderPanel(makeTransport({ list: vi.fn().mockResolvedValue([]) }));
    expect(await screen.findByText("暂无记忆")).toBeInTheDocument();

    const { toast } = renderPanel(makeTransport({ list: vi.fn().mockRejectedValue(new Error("boom")) }));
    await waitFor(() => expect(toast).toHaveBeenCalledWith("boom", "error"));
  });
});
