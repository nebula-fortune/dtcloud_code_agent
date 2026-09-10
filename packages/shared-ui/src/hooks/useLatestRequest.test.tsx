import { renderHook, act } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useLatestRequest } from "./useLatestRequest";

describe("useLatestRequest", () => {
  it("rejects stale sequences once a newer request begins", () => {
    const { result } = renderHook(() => useLatestRequest());
    const first = result.current.begin();
    const second = result.current.begin();
    expect(result.current.isCurrent(first)).toBe(false);
    expect(result.current.isCurrent(second)).toBe(true);
  });

  it("invalidate expires all in-flight sequences", () => {
    const { result } = renderHook(() => useLatestRequest());
    const seq = result.current.begin();
    act(() => result.current.invalidate());
    expect(result.current.isCurrent(seq)).toBe(false);
  });

  it("stays current when nothing newer started", () => {
    const { result } = renderHook(() => useLatestRequest());
    const seq = result.current.begin();
    expect(result.current.isCurrent(seq)).toBe(true);
  });
});
