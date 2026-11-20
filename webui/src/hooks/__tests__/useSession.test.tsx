import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useSession } from "../useSession";
import { fetchMode, newSession } from "../../lib/api";

vi.mock("../../lib/api", () => ({ newSession: vi.fn(), fetchMode: vi.fn().mockResolvedValue("build") }));

/** Flush the effect's setTimeout(0) probe plus the promise microtasks behind it. */
async function flushProbe() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 10));
  });
}

describe("useSession", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    localStorage.setItem("dtcode_session_id", "existing");
  });

  it("returns true and persists a successfully created session", async () => {
    vi.mocked(newSession).mockResolvedValue("new-session");
    const { result } = renderHook(() => useSession());

    let success = false;
    await act(async () => { success = await result.current.startNew(); });

    expect(success).toBe(true);
    expect(result.current.sessionId).toBe("new-session");
    expect(localStorage.getItem("dtcode_session_id")).toBe("new-session");
  });

  it("ignores re-entrant startNew calls while a creation is in flight", async () => {
    let resolveCreation: (id: string) => void = () => {};
    vi.mocked(newSession).mockImplementation(
      () => new Promise<string>((resolve) => { resolveCreation = resolve; })
    );
    const { result } = renderHook(() => useSession());
    await flushProbe(); // mount 探测（已有会话 existing）落定，不占用 newSession

    let first!: Promise<boolean>;
    act(() => { first = result.current.startNew(); });

    // 第一次请求未落地时的连点直接返回 false，不产生第二个会话。
    let second = true;
    await act(async () => { second = await result.current.startNew(); });
    expect(second).toBe(false);
    expect(newSession).toHaveBeenCalledTimes(1);

    await act(async () => { resolveCreation("created-once"); });
    expect(await first).toBe(true);
    expect(result.current.sessionId).toBe("created-once");
    expect(localStorage.getItem("dtcode_session_id")).toBe("created-once");

    // 落地后守卫解除，后续调用可再次创建。
    vi.mocked(newSession).mockResolvedValue("created-again");
    let third = false;
    await act(async () => { third = await result.current.startNew(); });
    expect(third).toBe(true);
    expect(newSession).toHaveBeenCalledTimes(2);
  });

  it("returns false and exposes a retryable offline state on failure", async () => {
    vi.mocked(newSession).mockRejectedValue(new Error("server unavailable"));
    const { result } = renderHook(() => useSession());
    await flushProbe(); // let the mount probe settle before calling startNew

    let success = true;
    await act(async () => { success = await result.current.startNew(); });
    expect(success).toBe(false);
    expect(result.current.error).toBe("server unavailable");
    expect(result.current.connectionState).toBe("offline");

    act(() => result.current.retryNow());
    expect(result.current.error).toBeNull();
    expect(result.current.connectionState).toBe("connecting");
  });

  it("drops the persisted session and creates a new one when the probe returns 404", async () => {
    const notFound = Object.assign(new Error("mode: HTTP 404"), { status: 404 });
    vi.mocked(fetchMode).mockImplementation(async (id?: string) => {
      if (id === "existing") throw notFound;
      return "build";
    });
    vi.mocked(newSession).mockResolvedValue("fresh-session");
    const { result } = renderHook(() => useSession());

    // 404 → drop → 新建 → 重探成功 是微任务级快速级联，中间的
    // "localStorage 已清但尚未写入新 id" 是不可稳定观测的瞬态——固定
    // sleep（coverage 满载下两种方向都能抢跑）与轮询它都会 flake。改用
    // 终态断言：newSession 恰一次（证明发生了 drop 而非无限重试）+
    // connected + 新 id 持久化，语义与原三段断言等价且确定。
    await vi.waitFor(() =>
      expect(result.current.connectionState).toBe("connected"),
    );
    expect(newSession).toHaveBeenCalledTimes(1);
    expect(result.current.sessionId).toBe("fresh-session");
    expect(localStorage.getItem("dtcode_session_id")).toBe("fresh-session");
  });

  it("keeps the persisted session on a network error and retries instead of creating a new one", async () => {
    vi.mocked(fetchMode).mockRejectedValue(new Error("connection refused"));
    const { result } = renderHook(() => useSession());

    await flushProbe();

    // Session is retained — never dropped, never replaced.
    expect(result.current.sessionId).toBe("existing");
    expect(localStorage.getItem("dtcode_session_id")).toBe("existing");
    expect(newSession).not.toHaveBeenCalled();
    expect(result.current.error).toBe("无法连接本地服务");
    expect(result.current.connectionState).toBe("offline");
  });
});
