import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SettingsConnectionSection } from "./SettingsConnectionSection";

const getMode = vi.hoisted(() => vi.fn());
const setMode = vi.hoisted(() => vi.fn());
const listSessions = vi.hoisted(() => vi.fn());

vi.mock("../../lib/tauri", () => ({
  tauriGetDaemonConnectionMode: (...args: unknown[]) => getMode(...args),
  tauriSetDaemonConnectionMode: (...args: unknown[]) => setMode(...args),
  tauriListSessions: (...args: unknown[]) => listSessions(...args),
}));

describe("SettingsConnectionSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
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
});
