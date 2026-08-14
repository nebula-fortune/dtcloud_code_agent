import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useTheme } from "./useTheme";

describe("useTheme", () => {
  beforeEach(() => {
    localStorage.clear();
    document.documentElement.removeAttribute("data-theme");
  });

  it("applies the saved theme and persists toggles", async () => {
    localStorage.setItem("dtcloud-theme", "light");
    const { result } = renderHook(() => useTheme());

    await waitFor(() => expect(document.documentElement).toHaveAttribute("data-theme", "light"));
    act(() => result.current.toggleTheme());

    await waitFor(() => {
      expect(result.current.theme).toBe("dark");
      expect(localStorage.getItem("dtcloud-theme")).toBe("dark");
    });
  });

  it("follows system changes and removes its listener", async () => {
    let listener: (() => void) | undefined;
    const media = {
      matches: false,
      addEventListener: vi.fn((_event: string, next: () => void) => { listener = next; }),
      removeEventListener: vi.fn(),
    };
    vi.spyOn(window, "matchMedia").mockReturnValue(media as unknown as MediaQueryList);
    const { result, unmount } = renderHook(() => useTheme());

    act(() => result.current.setThemeMode("system"));
    await waitFor(() => expect(document.documentElement).toHaveAttribute("data-theme", "light"));
    media.matches = true;
    act(() => listener?.());
    expect(document.documentElement).toHaveAttribute("data-theme", "dark");
    expect(localStorage.getItem("dtcloud-theme")).toBe("system");

    unmount();
    expect(media.removeEventListener).toHaveBeenCalledWith("change", expect.any(Function));
  });

  it("toggles a saved explicit theme", async () => {
    localStorage.setItem("dtcloud-theme", "dark");
    const { result } = renderHook(() => useTheme());
    act(() => result.current.toggleTheme());
    await waitFor(() => expect(result.current.theme).toBe("light"));
  });
});
