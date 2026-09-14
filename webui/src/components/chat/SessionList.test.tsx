import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { deleteSession, fetchSessions } from "../../lib/api";
import { useConfirm } from "@dtcloud/shared-ui/hooks/useConfirm";
import { ConfirmDialog } from "@dtcloud/shared-ui/components/ConfirmDialog";
import { SessionList } from "./SessionList";

vi.mock("../../lib/api", () => ({ fetchSessions: vi.fn(), deleteSession: vi.fn() }));

/** 复到 App 层接线：confirm 走真 useConfirm，ConfirmDialog 在测试里手动挂载
 *  （生产环境由 AppModals 的懒加载壳渲染）。 */
function ConfirmHarness({ children }: { children: (confirm: ReturnType<typeof useConfirm>["confirm"]) => React.ReactNode }) {
  const { confirm, state, handleResult } = useConfirm();
  return (
    <>
      {children(confirm)}
      <ConfirmDialog state={state} onResult={handleResult} />
    </>
  );
}

function renderList(props: Partial<Parameters<typeof SessionList>[0]> = {}) {
  return render(
    <ConfirmHarness>
      {(confirm) => (
        <SessionList
          currentSessionId="session-1"
          onSelect={vi.fn()}
          onNewSession={vi.fn()}
          onCurrentSessionDeleted={vi.fn()}
          confirm={confirm}
          {...props}
        />
      )}
    </ConfirmHarness>,
  );
}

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
    renderList();

    expect(await screen.findByText("统一会话恢复体验")).toBeInTheDocument();
    expect(screen.getByText("gpt-5.6-sol")).toBeInTheDocument();
    expect(screen.getByText(/恢复点 #3/)).toHaveTextContent("继续补齐会话列表测试");
    expect(screen.getByText("当前·运行中")).toBeInTheDocument();
  });

  it("restores the selected persisted session", async () => {
    const onSelect = vi.fn();
    renderList({ currentSessionId: "other", onSelect });

    await waitFor(() => expect(fetchSessions).toHaveBeenCalled());
    fireEvent.click(await screen.findByRole("button", { name: /统一会话恢复体验/ }));

    expect(onSelect).toHaveBeenCalledWith("session-1");
  });

  it("marks the active session row with aria-current", async () => {
    renderList();

    expect(await screen.findByRole("button", { name: /统一会话恢复体验/ })).toHaveAttribute("aria-current", "true");
  });

  it("删除当前会话：确认后调 deleteSession 并触发兑底回调", async () => {
    vi.mocked(deleteSession).mockResolvedValue({ ok: true, deleted: true });
    const onCurrentSessionDeleted = vi.fn();
    renderList({ onCurrentSessionDeleted });

    // 悬停出删除按钮（group-hover 控制可见性，jsdom 下直接 query 后 click）
    fireEvent.mouseEnter(await screen.findByText("统一会话恢复体验"));
    // 行内删除按钮带 aria-label，确认框按钮是可见文案——用 getAllBy 区分
    const deleteButton = screen.getAllByRole("button", { name: "删除会话" })[0];
    fireEvent.click(deleteButton);

    // 确认对话框出现（第二个“删除会话”按钮），点击确认
    const confirmButton = await waitFor(() => {
      const buttons = screen.getAllByRole("button", { name: "删除会话" });
      expect(buttons.length).toBeGreaterThanOrEqual(2);
      return buttons[buttons.length - 1];
    });
    fireEvent.click(confirmButton);

    await waitFor(() => {
      expect(deleteSession).toHaveBeenCalledWith("session-1");
      expect(onCurrentSessionDeleted).toHaveBeenCalled();
    });
  });
});
