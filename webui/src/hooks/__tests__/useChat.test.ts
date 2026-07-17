import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook } from "@testing-library/react";
import { useChat } from "../useChat";

vi.mock("../../lib/api", () => ({
  fetchHistory: vi.fn().mockResolvedValue([]),
  streamChat: vi.fn(),
  cancelChat: vi.fn().mockResolvedValue(undefined),
}));

describe("useChat", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("initializes with empty messages", () => {
    const { result } = renderHook(() => useChat("test-sid"));
    expect(result.current.messages).toEqual([]);
    expect(result.current.streaming).toBe(false);
  });

  it("formatElapsed produces MM:SS", () => {
    const { result } = renderHook(() => useChat("test-sid"));
    expect(result.current.formatElapsed(0)).toBe("00:00");
    expect(result.current.formatElapsed(65)).toBe("01:05");
    expect(result.current.formatElapsed(3661)).toBe("61:01");
  });
});
