import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ReviewPanel, type ReviewTransport } from "./ReviewPanel";

type Emit = (event: { event_type: string; data: string }) => void;

function makeTransport() {
  let emit: Emit | undefined;
  const cleanups: Array<() => void> = [];
  const transport: ReviewTransport = {
    start: vi.fn().mockImplementation(async (_paths, onEvent) => {
      emit = onEvent;
      const cleanup = vi.fn();
      cleanups.push(cleanup);
      return cleanup;
    }),
  };
  return { transport, emitRef: () => emit, cleanups };
}

/** B3 合帧后 chunk 走 rAF 缓冲：emit 后驱动一帧让 flush 落地。 */
async function flushFrame() {
  await new Promise((r) => requestAnimationFrame(() => r(null)));
}
describe("ReviewPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("reviews scoped files with a visible scope line", async () => {
    const { transport } = makeTransport();
    render(<ReviewPanel transport={transport} paths={["src/agent.rs", "src/git.rs"]} />);

    expect(screen.getByText("仅审查本轮涉及的 2 个文件")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "开始审查" }));
    await waitFor(() => expect(transport.start).toHaveBeenCalledWith(["src/agent.rs", "src/git.rs"], expect.any(Function)));
  });

  it("accumulates streamed chunks and renders markdown after done", async () => {
    const { transport, emitRef } = makeTransport();
    render(<ReviewPanel transport={transport} />);

    fireEvent.click(screen.getByRole("button", { name: "开始审查" }));
    await waitFor(() => expect(emitRef()).toBeDefined());
    emitRef()!({ event_type: "chunk", data: "### 总体评分\n" });
    emitRef()!({ event_type: "chunk", data: "⭐ 4/5 — 良好" });
    await flushFrame();
    expect(await screen.findByText(/总体评分/)).toBeInTheDocument();
    emitRef()!({ event_type: "done", data: "" });

    await waitFor(() => expect(screen.getByRole("button", { name: "开始审查" })).toBeEnabled());
    // done 后按 markdown 渲染（标题落成 h3）
    expect(document.querySelector(".md-content h3")).not.toBeNull();
  });

  it("settles stream errors visibly and releases the listener", async () => {
    const { transport, emitRef, cleanups } = makeTransport();
    render(<ReviewPanel transport={transport} />);

    fireEvent.click(screen.getByRole("button", { name: "开始审查" }));
    await waitFor(() => expect(emitRef()).toBeDefined());
    emitRef()!({ event_type: "error", data: "provider unavailable" });

    expect(await screen.findByRole("alert")).toHaveTextContent("provider unavailable");
    await waitFor(() => expect(cleanups[0]).toHaveBeenCalledOnce());
    expect(screen.getByRole("button", { name: "开始审查" })).toBeEnabled();
  });

  it("cleans up the previous listener on retry and surfaces start failures", async () => {
    let startCalls = 0;
    let firstEmit: Emit | undefined;
    const cleanup = vi.fn();
    const transport: ReviewTransport = {
      start: vi.fn().mockImplementation(async (_paths, onEvent) => {
        startCalls += 1;
        if (startCalls === 1) {
          firstEmit = onEvent;
          return cleanup;
        }
        throw new Error("stream refused");
      }),
    };
    render(<ReviewPanel transport={transport} />);

    fireEvent.click(screen.getByRole("button", { name: "开始审查" }));
    await waitFor(() => expect(firstEmit).toBeDefined());
    // 第一轮以 done 结算：监听清理、按钮回到可重试态
    firstEmit!({ event_type: "done", data: "" });
    await waitFor(() => expect(cleanup).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.getByRole("button", { name: "开始审查" })).toBeEnabled());

    // 重试：start 失败也要可见（此前失败后按钮弹回但页面零反馈）
    fireEvent.click(screen.getByRole("button", { name: "开始审查" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("stream refused");
    expect(transport.start).toHaveBeenCalledTimes(2);
  });

  it("releases the listener when unmounted while start is in flight", async () => {
    let resolveStart: (value: () => void) => void = () => {};
    const cleanup = vi.fn();
    const transport: ReviewTransport = {
      start: vi.fn().mockImplementation(
        () =>
          new Promise<() => void>((resolve) => {
            resolveStart = resolve;
          }),
      ),
    };
    const { unmount } = render(<ReviewPanel transport={transport} />);

    fireEvent.click(screen.getByRole("button", { name: "开始审查" }));
    unmount();
    resolveStart(cleanup);
    await waitFor(() => expect(cleanup).toHaveBeenCalledOnce());
  });
});
