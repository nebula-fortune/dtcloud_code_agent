import { renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { usePanelRefresh } from "./usePanelRefresh";

function dispatchVisible() {
  // jsdom 的 document.visibilityState 恒为 "visible"，直接派发事件即可
  document.dispatchEvent(new Event("visibilitychange"));
}

describe("usePanelRefresh", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("loads once on mount (panel activation)", () => {
    const load = vi.fn();
    renderHook(() => usePanelRefresh(load));
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("deduplicates focus + visibilitychange fired by a single window restore", () => {
    vi.useFakeTimers();
    const load = vi.fn();
    renderHook(() => usePanelRefresh(load));
    // 窗口从最小化恢复：focus 与 visibilitychange 接连触发，只应加载一次
    window.dispatchEvent(new Event("focus"));
    dispatchVisible();
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("reloads again once the dedup window has passed", () => {
    vi.useFakeTimers();
    const load = vi.fn();
    renderHook(() => usePanelRefresh(load));
    window.dispatchEvent(new Event("focus"));
    dispatchVisible();
    vi.setSystemTime(Date.now() + 500);
    window.dispatchEvent(new Event("focus"));
    expect(load).toHaveBeenCalledTimes(3);
  });

  it("stops reloading after unmount", () => {
    const load = vi.fn();
    const { unmount } = renderHook(() => usePanelRefresh(load));
    unmount();
    window.dispatchEvent(new Event("focus"));
    dispatchVisible();
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("reloads when extraDeps change", () => {
    const load = vi.fn();
    const { rerender } = renderHook(({ dep }) => usePanelRefresh(load, [dep]), {
      initialProps: { dep: "a" },
    });
    expect(load).toHaveBeenCalledTimes(1);
    rerender({ dep: "b" });
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("always invokes the latest load closure", () => {
    const first = vi.fn();
    const second = vi.fn();
    const { rerender } = renderHook(({ load }) => usePanelRefresh(load), {
      initialProps: { load: first },
    });
    rerender({ load: second });
    window.dispatchEvent(new Event("focus"));
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).toHaveBeenCalledTimes(1);
  });
});
