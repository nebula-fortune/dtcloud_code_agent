import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { formatElapsedTime, useElapsedTimer } from "./useElapsedTimer";
import { useMessageWindow } from "./useMessageWindow";

afterEach(() => vi.useRealTimers());

describe("shared hooks", () => {
  it("navigates bounded message history and returns to the latest page", () => {
    const messages = Array.from({ length: 8 }, (_, index) => index);
    const { result } = renderHook(() => useMessageWindow(messages, 3));
    expect(result.current.visibleMessages).toEqual([5, 6, 7]);
    act(() => result.current.showEarlier());
    expect(result.current.visibleMessages).toEqual([2, 3, 4]);
    expect(result.current.hiddenAfter).toBe(3);
    act(() => result.current.showLater());
    expect(result.current.visibleMessages).toEqual([5, 6, 7]);
    act(() => result.current.showLatest());
    expect(result.current.isFollowingLatest).toBe(true);
  });

  it("tracks elapsed time and stops cleanly", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-01-01T00:00:00Z"));
    const { result } = renderHook(() => useElapsedTimer());
    act(() => result.current.startTimer());
    act(() => vi.advanceTimersByTime(2500));
    expect(result.current.elapsed).toBe(2);
    expect(formatElapsedTime(125)).toBe("02:05");
    act(() => result.current.stopTimer());
    act(() => vi.advanceTimersByTime(2000));
    expect(result.current.elapsed).toBe(2);
  });
});
