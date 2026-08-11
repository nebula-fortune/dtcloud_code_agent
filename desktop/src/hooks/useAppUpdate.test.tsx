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
    vi.mocked(checkForUpdate).mockResolvedValue(null);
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
    expect(Number(localStorage.getItem("dtcloud-last-update-check"))).toBeGreaterThan(0);
  });

  it("retries transient failures without activating the six-hour throttle", async () => {
    vi.mocked(checkForUpdate)
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce({ available: true, version: "1.2.4", date: "", body: "" });
    const { result } = renderHook(() => useAppUpdate());

    await act(async () => vi.advanceTimersByTimeAsync(3000));
    expect(localStorage.getItem("dtcloud-last-update-check")).toBeNull();
    expect(checkForUpdate).toHaveBeenCalledTimes(1);

    await act(async () => vi.advanceTimersByTimeAsync(30_000));
    expect(checkForUpdate).toHaveBeenCalledTimes(2);
    expect(result.current.updateInfo?.version).toBe("1.2.4");
    expect(Number(localStorage.getItem("dtcloud-last-update-check"))).toBeGreaterThan(0);
  });

  it("skips startup checks while a successful result is still fresh", async () => {
    localStorage.setItem("dtcloud-last-update-check", String(Date.now()));
    renderHook(() => useAppUpdate());

    await act(async () => vi.advanceTimersByTimeAsync(3000));
    expect(checkForUpdate).not.toHaveBeenCalled();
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
