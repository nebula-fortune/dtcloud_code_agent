import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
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
});
