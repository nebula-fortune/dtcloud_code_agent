import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useBottomPanelHeight } from "../useBottomPanel";

const HEIGHT_KEY = "webui.bottomPanel.height";
const LEGACY_KEY = "webui.…ight";

describe("useBottomPanelHeight", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("defaults to 280 when nothing is stored", () => {
    const { result } = renderHook(() => useBottomPanelHeight());
    expect(result.current.height).toBe(280);
  });

  it("reads a previously stored bare number string", () => {
    localStorage.setItem(HEIGHT_KEY, "320");
    const { result } = renderHook(() => useBottomPanelHeight());
    expect(result.current.height).toBe(320);
  });

  it("migrates the legacy corrupted key once", () => {
    localStorage.setItem(LEGACY_KEY, "300");
    const { result } = renderHook(() => useBottomPanelHeight());
    expect(result.current.height).toBe(300);
    expect(localStorage.getItem(HEIGHT_KEY)).toBe("300");
    expect(localStorage.getItem(LEGACY_KEY)).toBeNull();
  });

  it("falls back to the default for corrupt values", () => {
    localStorage.setItem(HEIGHT_KEY, "not-a-number");
    const { result } = renderHook(() => useBottomPanelHeight());
    expect(result.current.height).toBe(280);
  });

  it("clamps resize between 120px and 70vh and persists", () => {
    const { result } = renderHook(() => useBottomPanelHeight());
    act(() => result.current.resize(100));
    expect(result.current.height).toBe(380);
    expect(localStorage.getItem(HEIGHT_KEY)).toBe("380");
    act(() => result.current.resize(-10000));
    expect(result.current.height).toBe(120);
    act(() => result.current.resize(100000));
    expect(result.current.height).toBe(Math.floor(window.innerHeight * 0.7));
  });
});
