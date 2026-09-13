import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useAppShell } from "./useAppShell";

function mockMatchMedia(matches: boolean) {
  window.matchMedia = vi.fn().mockImplementation((query: string) => ({
    matches,
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })) as unknown as typeof window.matchMedia;
}

function setViewport(width: number) {
  Object.defineProperty(window, "innerWidth", { writable: true, configurable: true, value: width });
}

beforeEach(() => {
  mockMatchMedia(false);
  // jsdom 默认 innerWidth=1024 会命中窄屏阈值（1099），初始侧栏会被收起
  setViewport(1440);
});

describe("useAppShell", () => {
  it("opens the explorer sidebar by default on wide layouts", () => {
    const { result } = renderHook(() => useAppShell());
    expect(result.current.compactLayout).toBe(false);
    expect(result.current.activeSidebar).toBe("explorer");
    expect(result.current.state.sidebarMode).toBe("full");
    expect(result.current.activeBottomPanel).toBeNull();
    expect(result.current.paletteOpen).toBe(false);
    expect(result.current.shortcutsOpen).toBe(false);
  });

  it("starts with the sidebar hidden on narrow layouts", () => {
    setViewport(1024);
    mockMatchMedia(true);
    const { result } = renderHook(() => useAppShell());
    expect(result.current.activeSidebar).toBeNull();
  });

  it("toggles the clicked ActivityBar panel closed, switches otherwise", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.handlePanelClick("search"));
    expect(result.current.activeSidebar).toBe("search");
    act(() => result.current.handlePanelClick("search"));
    expect(result.current.activeSidebar).toBeNull();
    act(() => result.current.handlePanelClick("git"));
    expect(result.current.activeSidebar).toBe("git");
  });

  it("toggleSidebar collapses when open and returns to explorer when closed", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.handlePanelClick("git"));
    act(() => result.current.toggleSidebar());
    expect(result.current.activeSidebar).toBeNull();
    act(() => result.current.toggleSidebar());
    expect(result.current.activeSidebar).toBe("explorer");
  });

  it("toggleTerminal toggles only the terminal bottom tab", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.toggleTerminal());
    expect(result.current.activeBottomPanel).toBe("terminal");
    act(() => result.current.toggleTerminal());
    expect(result.current.activeBottomPanel).toBeNull();
  });

  it("setActiveBottomPanel(null) closes the bottom panel", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.setActiveBottomPanel("agent"));
    expect(result.current.activeBottomPanel).toBe("agent");
    act(() => result.current.setActiveBottomPanel(null));
    expect(result.current.activeBottomPanel).toBeNull();
  });

  it("tracks palette mode and shortcuts dialog through the shell modal", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.openPalette("file"));
    expect(result.current.paletteOpen).toBe(true);
    expect(result.current.paletteMode).toBe("file");
    act(() => result.current.openPalette("command"));
    expect(result.current.paletteMode).toBe("command");
    act(() => result.current.closeModal());
    expect(result.current.paletteOpen).toBe(false);
    act(() => result.current.openShortcuts());
    expect(result.current.shortcutsOpen).toBe(true);
    act(() => result.current.closeModal());
    expect(result.current.shortcutsOpen).toBe(false);
  });
});
