import { renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { usePanelRefresh } from "./usePanelRefresh";

function dispatchVisible() {
  // jsdom 的 document.visibilityState 恒为 "visible"，直接派发事件即可
  document.dispatchEvent(new Event("visibilitychange"));
}

describe("usePanelRefresh", () => {
  it("loads once on mount (panel activation)", () => {
    const load = vi.fn();
    renderHook(() => usePanelRefresh(load));
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("reloads when the window regains focus or becomes visible again", () => {
    const load = vi.fn();
    renderHook(() => usePanelRefresh(load));
    window.dispatchEvent(new Event("focus"));
    dispatchVisible();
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
