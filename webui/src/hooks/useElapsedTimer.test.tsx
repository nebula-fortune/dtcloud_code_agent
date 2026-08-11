import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  formatElapsedTime,
  useElapsedTimer,
} from "@dtcloud/shared-ui/hooks/useElapsedTimer";

afterEach(() => {
  vi.useRealTimers();
});

describe("useElapsedTimer", () => {
  it("formats durations consistently", () => {
    expect(formatElapsedTime(0)).toBe("00:00");
    expect(formatElapsedTime(125)).toBe("02:05");
  });

  it("starts, stops, and cleans up its interval", () => {
    vi.useFakeTimers();
    vi.setSystemTime(0);
    const { result, unmount } = renderHook(() => useElapsedTimer());

    act(() => result.current.startTimer());
    act(() => {
      vi.advanceTimersByTime(2_000);
    });
    expect(result.current.elapsed).toBe(2);

    act(() => result.current.stopTimer());
    act(() => {
      vi.advanceTimersByTime(2_000);
    });
    expect(result.current.elapsed).toBe(2);

    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});
