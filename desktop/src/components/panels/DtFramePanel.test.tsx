import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DtFramePanel } from "./DtFramePanel";
import {
  tauriDtframeCreateModule, tauriDtframeDeleteModule, tauriDtframeDetectWorkspace,
  tauriDtframeListModules, tauriDtframeSetupReference,
} from "../../lib/tauri";
import { ToastContext } from "../common/useToast";
import type { DtframeEnvironment, DtframeModule } from "../../lib/tauri";

vi.mock("../../lib/tauri", () => ({
  tauriDtframeCreateModule: vi.fn(),
  tauriDtframeDeleteModule: vi.fn(),
  tauriDtframeDetectWorkspace: vi.fn(),
  tauriDtframeListModules: vi.fn(),
  tauriDtframeSetupReference: vi.fn(),
}));

const CHECKOUT: DtframeEnvironment = {
  in_workspace: true,
  is_checkout: true,
  workspace: "D:/ws/dt_frame",
  version: "0.2.1",
  cargo: "cargo 1.90.0",
  rustc: "rustc 1.90.0",
  reference_installed: false,
};

const TASK: DtframeModule = {
  name: "business_task",
  path: "D:/ws/dt_frame/crates/dtadmin/src/business.rs",
  doc: "任务管理",
  routes: ["GET /business/task/list", "POST /business/task"],
  perms: ["business:task:list", "business:task:add"],
  tables: ["business_task"],
  generated: false,
};

function renderPanel() {
  const toast = vi.fn();
  const view = render(
    <ToastContext.Provider value={{ toast }}>
      <DtFramePanel />
    </ToastContext.Provider>,
  );
  return { toast, ...view };
}

describe("DtFramePanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriDtframeDetectWorkspace).mockResolvedValue(CHECKOUT);
    vi.mocked(tauriDtframeListModules).mockResolvedValue([TASK]);
    vi.mocked(tauriDtframeCreateModule).mockResolvedValue({
      module: "business_purchase_order",
      handler_path: "D:/ws/crates/dtadmin/src/business_purchase_order.rs",
      snippet_dir: "D:/home/dtframe-scaffold/business_purchase_order",
      snippets: [],
    });
    vi.mocked(tauriDtframeDeleteModule).mockResolvedValue(undefined);
    vi.mocked(tauriDtframeSetupReference).mockResolvedValue("ok");
  });

  it("shows the workspace status, its modules and the reference-clone entry point", async () => {
    renderPanel();

    expect(await screen.findByText("dtframe.workspaceOk")).toBeInTheDocument();
    expect(screen.getByText("0.2.1")).toBeInTheDocument();
    expect(screen.getByText("cargo 1.90.0 / rustc 1.90.0")).toBeInTheDocument();
    // 参考源码未克隆：给出一键克隆。
    expect(screen.getByRole("button", { name: "dtframe.referenceSetup" })).toBeInTheDocument();

    const row = await screen.findByRole("button", { name: /business_task/ });
    fireEvent.click(row);
    expect(screen.getByText("任务管理")).toBeInTheDocument();
    expect(screen.getByText("GET /business/task/list")).toBeInTheDocument();
    expect(screen.getByText("POST /business/task")).toBeInTheDocument();
  });

  it("explains itself and offers nothing destructive outside a dt_frame workspace", async () => {
    vi.mocked(tauriDtframeDetectWorkspace).mockResolvedValue({
      ...CHECKOUT,
      in_workspace: false,
      is_checkout: false,
      workspace: null,
      version: null,
    });
    renderPanel();

    expect(await screen.findByText("dtframe.notWorkspace")).toBeInTheDocument();
    expect(screen.getByText("dtframe.notWorkspaceHint")).toBeInTheDocument();
    // 不扫源码，也不给会写文件的入口。
    expect(tauriDtframeListModules).not.toHaveBeenCalled();
    expect(screen.queryByPlaceholderText("dtframe.moduleNamePlaceholder")).not.toBeInTheDocument();
  });

  it("still refuses to offer module operations for a project that only depends on dt_frame", async () => {
    vi.mocked(tauriDtframeDetectWorkspace).mockResolvedValue({ ...CHECKOUT, is_checkout: false });
    renderPanel();

    expect(await screen.findByText("dtframe.downstreamOnly")).toBeInTheDocument();
    expect(screen.getByText("dtframe.requiresCheckout")).toBeInTheDocument();
    expect(screen.queryByPlaceholderText("dtframe.moduleNamePlaceholder")).not.toBeInTheDocument();
  });

  it("rejects names that are not snake_case before touching the backend", async () => {
    const { toast } = renderPanel();
    fireEvent.change(await screen.findByPlaceholderText("dtframe.moduleNamePlaceholder"), {
      target: { value: "Purchase-Order" },
    });
    fireEvent.click(screen.getByRole("button", { name: "common.create" }));

    await waitFor(() => expect(toast).toHaveBeenCalledWith("dtframe.invalidName", "error"));
    expect(tauriDtframeCreateModule).not.toHaveBeenCalled();
  });

  it("creates a module with the trimmed name and label, then reloads the list", async () => {
    const { toast } = renderPanel();
    fireEvent.change(await screen.findByPlaceholderText("dtframe.moduleNamePlaceholder"), {
      target: { value: " purchase_order " },
    });
    fireEvent.change(screen.getByPlaceholderText("dtframe.labelPlaceholder"), {
      target: { value: "采购订单" },
    });
    fireEvent.click(screen.getByRole("button", { name: "common.create" }));

    await waitFor(() =>
      expect(tauriDtframeCreateModule).toHaveBeenCalledWith("purchase_order", "采购订单"),
    );
    await waitFor(() => expect(toast).toHaveBeenCalledWith("dtframe.created", "success"));
    expect(tauriDtframeListModules).toHaveBeenCalledTimes(2);
  });

  it("deletes only after the confirmation that spells out the manual cleanup", async () => {
    renderPanel();
    fireEvent.click(await screen.findByRole("button", { name: /dtframe\.delete/ }));
    expect(tauriDtframeDeleteModule).not.toHaveBeenCalled();

    // 确认框的确认按钮文案是通用的 common.confirm。
    fireEvent.click(await screen.findByRole("button", { name: "common.confirm" }));
    await waitFor(() => expect(tauriDtframeDeleteModule).toHaveBeenCalledWith("business_task"));
  });

  it("surfaces backend failures as an error toast instead of throwing", async () => {
    vi.mocked(tauriDtframeCreateModule).mockRejectedValue(new Error("module exists"));
    const { toast } = renderPanel();
    fireEvent.change(await screen.findByPlaceholderText("dtframe.moduleNamePlaceholder"), {
      target: { value: "business_task" },
    });
    fireEvent.click(screen.getByRole("button", { name: "common.create" }));

    await waitFor(() => expect(toast).toHaveBeenCalledWith("module exists", "error"));
  });
});
