import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SettingsConnectionSection } from "./SettingsConnectionSection";

const getMode = vi.hoisted(() => vi.fn());
const setMode = vi.hoisted(() => vi.fn());
const listSessions = vi.hoisted(() => vi.fn());
const getAutostart = vi.hoisted(() => vi.fn());
const setAutostart = vi.hoisted(() => vi.fn());
const getProjectPath = vi.hoisted(() => vi.fn());

// importOriginal：组件还从 ../../lib/tauri 取类型守卫 isDaemonAutostartState。
vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  tauriGetDaemonConnectionMode: (...args: unknown[]) => getMode(...args),
  tauriSetDaemonConnectionMode: (...args: unknown[]) => setMode(...args),
  tauriListSessions: (...args: unknown[]) => listSessions(...args),
  tauriGetDaemonAutostart: () => getAutostart(),
  tauriSetDaemonAutostart: (...args: unknown[]) => setAutostart(...args),
  tauriGetProjectPath: () => getProjectPath(),
}));

const autostartCheckbox = () =>
  screen.findByRole("checkbox", { name: /settings\.daemon\.autostartLabel/ });

describe("SettingsConnectionSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    getAutostart.mockResolvedValue("disabled");
  });

  it("reflects the configured mode and renders the session preview", async () => {
    getMode.mockResolvedValue("shared");
    listSessions.mockResolvedValue({
      sessions: [
        {
          id: "s1",
          task_summary: "修复调度器",
          status: "saved",
          model: "glm-5",
          updated_at: "2026-10-26 10:00:00",
          message_count: 3,
          turn_count: 1,
          recovery_point: "…",
        },
      ],
    });

    render(<SettingsConnectionSection />);
    await waitFor(() => {
      expect(getMode).toHaveBeenCalled();
    });
    const shared = await screen.findByRole("radio", {
      name: /settings\.daemon\.mode_shared/,
    });
    expect(shared).toBeChecked();
    expect(
      await screen.findByText("修复调度器"),
    ).toBeInTheDocument();
    expect(screen.getByText("settings.daemon.sessionsTitle")).toBeInTheDocument();
  });

  it("switches mode on selection and hints restart", async () => {
    getMode.mockResolvedValue("in_process");
    listSessions.mockResolvedValue({ sessions: [] });
    setMode.mockResolvedValue(undefined);

    render(<SettingsConnectionSection />);
    const shared = await screen.findByRole("radio", {
      name: /settings\.daemon\.mode_shared/,
    });
    expect(shared).not.toBeChecked();

    fireEvent.click(shared);
    await waitFor(() => {
      expect(setMode).toHaveBeenCalledWith("shared");
    });
    expect(
      await screen.findByText("settings.daemon.restartHint"),
    ).toBeInTheDocument();
  });

  it("surfaces backend errors without crashing", async () => {
    getMode.mockResolvedValue("in_process");
    listSessions.mockRejectedValue(new Error("[daemon_off] daemon not running"));

    render(<SettingsConnectionSection />);
    expect(
      await screen.findByText(/\[daemon_off\]/),
    ).toBeInTheDocument();
    // 模式单选仍可用（in_process 默认选中）。
    const inProcess = screen.getByRole("radio", {
      name: /settings\.daemon\.mode_in_process/,
    });
    expect(inProcess).toBeChecked();
  });

  // 登录自启（G1）：daemon 是单工作区的，开启时把当前项目登记为工作区。
  it("registers the current project as the daemon workspace when autostart is enabled", async () => {
    getMode.mockResolvedValue("in_process");
    listSessions.mockResolvedValue({ sessions: [] });
    getProjectPath.mockResolvedValue("D:\\work\\demo");
    setAutostart.mockResolvedValue(undefined);

    render(<SettingsConnectionSection />);
    const box = await autostartCheckbox();
    await waitFor(() => expect(box).toBeEnabled());
    expect(box).not.toBeChecked();

    fireEvent.click(box);
    await waitFor(() => expect(setAutostart).toHaveBeenCalledWith(true, "D:\\work\\demo"));
    await waitFor(() => expect(box).toBeChecked());
    expect(
      await screen.findByText("settings.daemon.autostartEnabledHint"),
    ).toBeInTheDocument();
  });

  it("surfaces autostart failures and leaves the toggle unchecked", async () => {
    getMode.mockResolvedValue("in_process");
    listSessions.mockResolvedValue({ sessions: [] });
    getProjectPath.mockResolvedValue("");
    setAutostart.mockRejectedValue(new Error("[no_project] 请先打开项目"));

    render(<SettingsConnectionSection />);
    const box = await autostartCheckbox();
    await waitFor(() => expect(box).toBeEnabled());

    fireEvent.click(box);
    expect(await screen.findByText(/\[no_project\]/)).toBeInTheDocument();
    expect(box).not.toBeChecked();
  });

  it("disables the autostart toggle where login autostart is unsupported", async () => {
    getMode.mockResolvedValue("in_process");
    listSessions.mockResolvedValue({ sessions: [] });
    getAutostart.mockResolvedValue("unsupported");

    render(<SettingsConnectionSection />);
    const box = await autostartCheckbox();
    expect(
      await screen.findByText("settings.daemon.autostartUnsupported"),
    ).toBeInTheDocument();
    expect(box).toBeDisabled();
  });
});
