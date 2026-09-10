import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { McpPanel } from "./McpPanel";
import {
  tauriListMcpServers, tauriInstallMcpServer, tauriUninstallMcpServer,
} from "../../lib/tauri";
import { ToastContext } from "../common/useToast";
import type { McpServer } from "../../lib/tauri";

vi.mock("../../lib/tauri", () => ({
  tauriListMcpServers: vi.fn(),
  tauriInstallMcpServer: vi.fn(),
  tauriUninstallMcpServer: vi.fn(),
}));

const SERVER: McpServer = {
  name: "context7",
  command: "npx",
  args: ["-y", "@upstash/context7-mcp"],
  env: {},
  source: "user",
};

function renderPanel() {
  const toast = vi.fn();
  const view = render(
    <ToastContext.Provider value={{ toast }}>
      <McpPanel />
    </ToastContext.Provider>,
  );
  return { toast, ...view };
}

describe("McpPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriListMcpServers).mockResolvedValue([SERVER]);
    vi.mocked(tauriInstallMcpServer).mockResolvedValue(undefined);
    vi.mocked(tauriUninstallMcpServer).mockResolvedValue(undefined);
  });

  it("lists servers and expands the command line details", async () => {
    renderPanel();

    const row = await screen.findByRole("button", { name: /context7/ });
    expect(row).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(row);
    expect(screen.getByText("mcp.commandLine")).toBeInTheDocument();
    // 展开块逐行展示 command + args（收起行也有拼接预览，须定位到展开 pre）
    const expanded = screen.getByText("mcp.commandLine").parentElement?.querySelector("pre");
    expect(expanded).not.toBeNull();
    expect(expanded!.textContent).toBe("npx\n-y\n@upstash/context7-mcp");
    expect(row).toHaveAttribute("aria-expanded", "true");

    // 再点收起
    fireEvent.click(row);
    expect(screen.queryByText("mcp.commandLine")).not.toBeInTheDocument();
  });

  it("wraps install failures with the translated message (not a bare error string)", async () => {
    vi.mocked(tauriInstallMcpServer).mockRejectedValue(new Error("git clone failed"));
    const { toast } = renderPanel();

    fireEvent.change(await screen.findByPlaceholderText("mcp.installPlaceholder"), {
      target: { value: "https://example.com/mcp" },
    });
    fireEvent.click(screen.getByRole("button", { name: "mcp.install" }));

    // 回归：此前双层 formatError 使带 message 的错误透传裸 "git clone failed"
    await waitFor(() => expect(toast).toHaveBeenCalledWith("mcp.installFailed", "error"));
    expect(toast).not.toHaveBeenCalledWith("git clone failed", "error");
  });

  it("uninstalls after confirmation", async () => {
    renderPanel();

    // 桌面测试 mock 的 t 只在 key 内替换插值，aria-label 为裸 key "mcp.uninstall"
    fireEvent.click(await screen.findByRole("button", { name: "mcp.uninstall" }));
    // 确认对话框弹出（确认按钮文案为自定义的 common.delete），确认后调用卸载
    fireEvent.click(await screen.findByRole("button", { name: "common.delete" }));

    await waitFor(() => expect(tauriUninstallMcpServer).toHaveBeenCalledWith("context7"));
  });
});
