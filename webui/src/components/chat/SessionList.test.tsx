import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fetchSessions } from "../../lib/api";
import { SessionList } from "./SessionList";

vi.mock("../../lib/api", () => ({ fetchSessions: vi.fn() }));

describe("SessionList", () => {
  beforeEach(() => {
    vi.mocked(fetchSessions).mockResolvedValue([
      {
        id: "session-1",
        taskSummary: "统一会话恢复体验",
        status: "running",
        model: "gpt-5.6-sol",
        updatedAt: "2026-08-09 12:00:00",
        messageCount: 12,
        turnCount: 3,
        recoveryPoint: "继续补齐会话列表测试",
      },
    ]);
  });

  it("shows task, runtime, model and recovery metadata", async () => {
    render(<SessionList currentSessionId="session-1" onSelect={vi.fn()} onNewSession={vi.fn()} />);

    expect(await screen.findByText("统一会话恢复体验")).toBeInTheDocument();
    expect(screen.getByText("gpt-5.6-sol")).toBeInTheDocument();
    expect(screen.getByText(/恢复点 #3/)).toHaveTextContent("继续补齐会话列表测试");
    expect(screen.getByText("当前·运行中")).toBeInTheDocument();
  });

  it("restores the selected persisted session", async () => {
    const onSelect = vi.fn();
    render(<SessionList currentSessionId="other" onSelect={onSelect} onNewSession={vi.fn()} />);

    await waitFor(() => expect(fetchSessions).toHaveBeenCalled());
    fireEvent.click(await screen.findByRole("button", { name: /统一会话恢复体验/ }));

    expect(onSelect).toHaveBeenCalledWith("session-1");
  });

  it("marks the active session row with aria-current", async () => {
    render(<SessionList currentSessionId="session-1" onSelect={vi.fn()} onNewSession={vi.fn()} />);

    expect(await screen.findByRole("button", { name: /统一会话恢复体验/ })).toHaveAttribute("aria-current", "true");
  });
});
