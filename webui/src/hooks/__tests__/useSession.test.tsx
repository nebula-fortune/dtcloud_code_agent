import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useSession } from "../useSession";
import { newSession } from "../../lib/api";

vi.mock("../../lib/api", () => ({ newSession: vi.fn() }));

describe("useSession", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    localStorage.setItem("dtcode_session_id", "existing");
  });

  it("returns true and persists a successfully created session", async () => {
    vi.mocked(newSession).mockResolvedValue("new-session");
    const { result } = renderHook(() => useSession());

    let success = false;
    await act(async () => { success = await result.current.startNew(); });

    expect(success).toBe(true);
    expect(result.current.sessionId).toBe("new-session");
    expect(localStorage.getItem("dtcode_session_id")).toBe("new-session");
  });

  it("returns false and exposes a dismissible error on failure", async () => {
    vi.mocked(newSession).mockRejectedValue(new Error("server unavailable"));
    const { result } = renderHook(() => useSession());

    let success = true;
    await act(async () => { success = await result.current.startNew(); });
    expect(success).toBe(false);
    expect(result.current.error).toBe("server unavailable");

    act(() => result.current.clearError());
    expect(result.current.error).toBeNull();
  });
});
