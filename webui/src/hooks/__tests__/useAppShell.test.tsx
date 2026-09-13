import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SIDEBAR_STORAGE_KEY } from "../../lib/sidebarState";
import { useAppShell } from "../useAppShell";

describe("useAppShell", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: false } as MediaQueryList);
  });

  it("defaults to full/explorer on wide screens", () => {
    const { result } = renderHook(() => useAppShell());
    expect(result.current.state).toEqual({
      sidebarMode: "full",
      activePanel: "explorer",
      bottomTab: null,
      modal: null,
    });
  });

  it("defaults to compact on narrow screens", () => {
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
    const { result } = renderHook(() => useAppShell());
    expect(result.current.state.sidebarMode).toBe("compact");
  });

  it("restores a persisted sidebar slice", () => {
    localStorage.setItem(SIDEBAR_STORAGE_KEY, JSON.stringify({ mode: "hidden", panel: "git" }));
    const { result } = renderHook(() => useAppShell());
    expect(result.current.state.sidebarMode).toBe("hidden");
    expect(result.current.state.activePanel).toBe("git");
  });

  it("persists sidebar mode/panel changes", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.actions.cycleSidebar());
    act(() => result.current.actions.selectPanel("git"));
    expect(JSON.parse(localStorage.getItem(SIDEBAR_STORAGE_KEY) ?? "{}")).toEqual({
      mode: "full",
      panel: "git",
    });
  });

  it("escape closes a modal before touching the sidebar", () => {
    const { result } = renderHook(() => useAppShell());
    act(() => result.current.actions.openModal("shortcuts"));
    act(() => result.current.actions.escape());
    expect(result.current.state.modal).toBeNull();
    expect(result.current.state.sidebarMode).toBe("full");
    act(() => result.current.actions.escape());
    expect(result.current.state.sidebarMode).toBe("compact");
  });
});
