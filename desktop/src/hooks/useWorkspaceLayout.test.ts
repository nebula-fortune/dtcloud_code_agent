import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { LAYOUT_SIZE_LIMITS, useWorkspaceLayout } from "./useWorkspaceLayout";

const KEYS = {
  sidebarWidth: "dtcloud-layout-sidebar-width",
  chatWidth: "dtcloud-layout-chat-width",
  bottomPanelHeight: "dtcloud-layout-bottom-height",
} as const;

beforeEach(() => {
  window.localStorage.clear();
  // jsdom 未实现 matchMedia，useResponsiveLayout 需要它。
  window.matchMedia = vi.fn().mockImplementation((query: string) => ({
    matches: false,
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })) as unknown as typeof window.matchMedia;
});

describe("useWorkspaceLayout persistence", () => {
  it("uses defaults when nothing is persisted", () => {
    const { result } = renderHook(() => useWorkspaceLayout());
    expect(result.current.sidebarWidth).toBe(LAYOUT_SIZE_LIMITS.sidebarWidth.fallback);
    expect(result.current.chatWidth).toBe(LAYOUT_SIZE_LIMITS.chatWidth.fallback);
    expect(result.current.bottomPanelHeight).toBe(LAYOUT_SIZE_LIMITS.bottomPanelHeight.fallback);
  });

  it("persists resized sizes to localStorage", () => {
    const { result } = renderHook(() => useWorkspaceLayout());
    act(() => result.current.resizeSidebar(40));
    act(() => result.current.resizeChat(20));
    act(() => result.current.resizeBottomPanel(-12));
    expect(result.current.sidebarWidth).toBe(320);
    expect(result.current.chatWidth).toBe(400);
    expect(result.current.bottomPanelHeight).toBe(300);
    expect(window.localStorage.getItem(KEYS.sidebarWidth)).toBe("320");
    expect(window.localStorage.getItem(KEYS.chatWidth)).toBe("400");
    expect(window.localStorage.getItem(KEYS.bottomPanelHeight)).toBe("300");
  });

  it("restores persisted sizes on mount", () => {
    window.localStorage.setItem(KEYS.sidebarWidth, "350");
    window.localStorage.setItem(KEYS.chatWidth, "500");
    window.localStorage.setItem(KEYS.bottomPanelHeight, "200");
    const { result } = renderHook(() => useWorkspaceLayout());
    expect(result.current.sidebarWidth).toBe(350);
    expect(result.current.chatWidth).toBe(500);
    expect(result.current.bottomPanelHeight).toBe(200);
  });

  it("clamps persisted values outside the allowed range", () => {
    window.localStorage.setItem(KEYS.sidebarWidth, "9999");
    window.localStorage.setItem(KEYS.chatWidth, "10");
    const { result } = renderHook(() => useWorkspaceLayout());
    expect(result.current.sidebarWidth).toBe(LAYOUT_SIZE_LIMITS.sidebarWidth.max);
    expect(result.current.chatWidth).toBe(LAYOUT_SIZE_LIMITS.chatWidth.min);
  });

  it("falls back to defaults for unparsable persisted values", () => {
    window.localStorage.setItem(KEYS.sidebarWidth, "not-a-number");
    const { result } = renderHook(() => useWorkspaceLayout());
    expect(result.current.sidebarWidth).toBe(LAYOUT_SIZE_LIMITS.sidebarWidth.fallback);
  });

  it("falls back to defaults when localStorage is unavailable", () => {
    const getItem = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("denied");
    });
    const { result } = renderHook(() => useWorkspaceLayout());
    expect(result.current.sidebarWidth).toBe(LAYOUT_SIZE_LIMITS.sidebarWidth.fallback);
    act(() => result.current.resizeSidebar(40));
    expect(result.current.sidebarWidth).toBe(320);
    getItem.mockRestore();
    setItem.mockRestore();
  });
});
