import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { checkForUpdate, downloadAndInstallUpdate } from "../lib/tauri";
import { useAppUpdate } from "./useAppUpdate";

vi.mock("../lib/tauri", () => ({
  checkForUpdate: vi.fn(),
  downloadAndInstallUpdate: vi.fn(),
}));

describe("useAppUpdate", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("checks after startup and exposes an available update", async () => {
    vi.mocked(checkForUpdate).mockResolvedValue({ available: true, version: "1.2.3", date: "", body: "" });
    const { result } = renderHook(() => useAppUpdate());

    await act(async () => vi.advanceTimersByTimeAsync(3000));
    expect(result.current.updateInfo?.version).toBe("1.2.3");
  });

  it("tracks installation progress and dismisses after success", async () => {
    vi.mocked(downloadAndInstallUpdate).mockImplementation(async (onProgress) => {
      onProgress?.({ downloaded: 5, contentLength: 10, ratio: 0.5 });
      return "1.2.3";
    });
    const { result } = renderHook(() => useAppUpdate());

    await act(async () => result.current.applyUpdate());
    expect(result.current.downloadProgress).toBeNull();
    expect(result.current.dismissed).toBe(true);
  });
});
