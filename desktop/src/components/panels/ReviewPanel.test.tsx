import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { onReviewEvent, tauriCodeReview } from "../../lib/tauri";
import { ReviewPanel } from "./ReviewPanel";

vi.mock("../../lib/tauri", () => ({
  onReviewEvent: vi.fn(),
  tauriCodeReview: vi.fn(),
}));

describe("ReviewPanel", () => {
  beforeEach(() => {
    vi.mocked(onReviewEvent).mockReset();
    vi.mocked(tauriCodeReview).mockReset();
    vi.mocked(onReviewEvent).mockResolvedValue(vi.fn());
    vi.mocked(tauriCodeReview).mockResolvedValue(undefined);
  });

  it("reviews only files from the completed turn", async () => {
    render(<ReviewPanel paths={["src/agent.rs", "src/git.rs"]} />);

    expect(screen.getByText("review.scope")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "review.start" }));

    await waitFor(() => {
      expect(tauriCodeReview).toHaveBeenCalledWith(["src/agent.rs", "src/git.rs"]);
    });
  });

  it("surfaces a visible error when starting the review fails", async () => {
    // 启动失败：监听器须清理且错误必须可见（此前按钮弹回但页面零反馈）
    const unlisten = vi.fn();
    vi.mocked(onReviewEvent).mockResolvedValue(unlisten);
    vi.mocked(tauriCodeReview).mockRejectedValue(new Error("provider unavailable"));

    render(<ReviewPanel />);
    fireEvent.click(screen.getByRole("button", { name: "review.start" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("provider unavailable");
    expect(screen.getByRole("button", { name: "review.start" })).toBeEnabled();
    await waitFor(() => expect(unlisten).toHaveBeenCalledOnce());
  });

  it("accumulates streamed chunks and settles on done", async () => {
    let emit: ((event: { event_type: string; data: string }) => void) | undefined;
    vi.mocked(onReviewEvent).mockImplementation((handler) => {
      emit = handler;
      return Promise.resolve(vi.fn());
    });

    render(<ReviewPanel />);
    fireEvent.click(screen.getByRole("button", { name: "review.start" }));

    await waitFor(() => expect(emit).toBeDefined());
    emit!({ event_type: "chunk", data: "问题 1" });
    emit!({ event_type: "chunk", data: "\n问题 2" });
    emit!({ event_type: "done", data: "" });

    expect(await screen.findByText(/问题 1/)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "review.start" })).toBeEnabled());
  });
});
