import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RulesPanel, type RuleFile, type RulesTransport } from "./RulesPanel";
import { ToastContext } from "../Toast";

function rule(name: string, overrides: Partial<RuleFile> = {}): RuleFile {
  return { name, path: `/rules/${name}.md`, source: "project", content: `# ${name}`, ...overrides };
}

function makeTransport(overrides: Partial<RulesTransport> = {}): RulesTransport {
  return {
    list: vi.fn().mockResolvedValue([rule("alpha"), rule("beta")]),
    create: vi.fn().mockResolvedValue(undefined),
    save: vi.fn().mockResolvedValue(undefined),
    delete: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

function renderPanel(transport: RulesTransport, onDirtyChange?: (dirty: boolean) => void) {
  const toast = vi.fn();
  render(
    <ToastContext.Provider value={{ toast }}>
      <RulesPanel transport={transport} onDirtyChange={onDirtyChange} />
    </ToastContext.Provider>,
  );
  return { toast };
}

describe("RulesPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("loads the list and auto-selects the first rule into the editor", async () => {
    renderPanel(makeTransport());
    expect(await screen.findByRole("button", { name: "alpha" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "beta" })).toBeInTheDocument();
    // 首条自动选中，编辑卡载入其内容
    expect(screen.getByRole("textbox", { name: /alpha/ })).toHaveValue("# alpha");
  });

  it("creates a rule via the create form (Enter) and reloads", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    await screen.findByRole("button", { name: "alpha" });

    fireEvent.click(screen.getByRole("button", { name: "+ 新建" }));
    const input = screen.getByPlaceholderText("规则名称");
    fireEvent.change(input, { target: { value: "gamma" } });
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => expect(transport.create).toHaveBeenCalledWith("gamma", ""));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("saves edits with dirty tracking and success toast", async () => {
    const transport = makeTransport();
    const { toast } = renderPanel(transport);
    await screen.findByRole("button", { name: "alpha" });

    fireEvent.change(screen.getByRole("textbox", { name: /alpha/ }), { target: { value: "# alpha v2" } });
    expect(screen.getByText("未保存")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /保存/ }));
    await waitFor(() => expect(transport.save).toHaveBeenCalledWith("/rules/alpha.md", "# alpha v2"));
    expect(toast).toHaveBeenCalledWith("已保存", "success");
    // 保存后 dirty 提示消失
    expect(screen.queryByText("未保存")).not.toBeInTheDocument();
  });

  it("reports draft dirtiness to the host (edit + create form)", async () => {
    const transport = makeTransport();
    const onDirtyChange = vi.fn();
    renderPanel(transport, onDirtyChange);
    await screen.findByRole("button", { name: "alpha" });

    // 编辑未保存 → true；保存后回 false
    fireEvent.change(screen.getByRole("textbox", { name: /alpha/ }), { target: { value: "# v2" } });
    await waitFor(() => expect(onDirtyChange).toHaveBeenLastCalledWith(true));
    fireEvent.click(screen.getByRole("button", { name: /保存/ }));
    await waitFor(() => expect(onDirtyChange).toHaveBeenLastCalledWith(false));

    // 新建表单填名字也算草稿
    fireEvent.click(screen.getByRole("button", { name: "+ 新建" }));
    fireEvent.change(screen.getByPlaceholderText("规则名称"), { target: { value: "gamma" } });
    await waitFor(() => expect(onDirtyChange).toHaveBeenLastCalledWith(true));
  });

  it("deletes a rule after confirmation", async () => {
    const transport = makeTransport();
    renderPanel(transport);
    const betaItem = await screen.findByRole("button", { name: "beta" });

    fireEvent.click(within(betaItem.closest(".group") as HTMLElement).getByRole("button", { name: "删除" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("确定删除\"beta\"？");
    fireEvent.click(within(dialog).getByRole("button", { name: "删除" }));

    await waitFor(() => expect(transport.delete).toHaveBeenCalledWith("/rules/beta.md"));
    await waitFor(() => expect(transport.list).toHaveBeenCalledTimes(2));
  });

  it("asks before switching away from unsaved edits; cancel keeps editing", async () => {
    renderPanel(makeTransport());
    await screen.findByRole("button", { name: "alpha" });
    fireEvent.change(screen.getByRole("textbox", { name: /alpha/ }), { target: { value: "dirty" } });

    fireEvent.click(screen.getByRole("button", { name: "beta" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("当前规则有未保存的修改，放弃吗？");
    fireEvent.click(within(dialog).getByRole("button", { name: "取消" }));

    // 取消切换：仍选中 alpha，草稿保留
    expect(screen.getByRole("textbox", { name: /alpha/ })).toHaveValue("dirty");
  });

  it("shows the empty state and surfaces load failures as error toast", async () => {
    renderPanel(makeTransport({ list: vi.fn().mockResolvedValue([]) }));
    expect(await screen.findByText("还没有规则，点击右上角新建")).toBeInTheDocument();

    vi.clearAllMocks();
    const failing = renderPanel(makeTransport({ list: vi.fn().mockRejectedValue(new Error("boom")) }));
    await waitFor(() => expect(failing.toast).toHaveBeenCalledWith("boom", "error"));
  });
});
