import { beforeEach, describe, expect, it, vi } from "vitest";
import { memoriesTransport } from "./memoriesTransport";
import { tauriDeleteMemory, tauriListMemories, tauriSetMemory } from "./tauri";

vi.mock("./tauri", () => ({
  tauriListMemories: vi.fn(),
  tauriSetMemory: vi.fn(),
  tauriDeleteMemory: vi.fn(),
}));

describe("memoriesTransport", () => {
  beforeEach(() => vi.clearAllMocks());

  it("透传 list 结果", async () => {
    vi.mocked(tauriListMemories).mockResolvedValue([{ key: "k", value: "v" }]);
    await expect(memoriesTransport.list()).resolves.toEqual([{ key: "k", value: "v" }]);
  });

  it("set/delete 映射到对应 Tauri 命令", async () => {
    vi.mocked(tauriSetMemory).mockResolvedValue(undefined);
    vi.mocked(tauriDeleteMemory).mockResolvedValue(undefined);

    await memoriesTransport.set("k", "v");
    await memoriesTransport.delete("k");

    expect(tauriSetMemory).toHaveBeenCalledWith("k", "v");
    expect(tauriDeleteMemory).toHaveBeenCalledWith("k");
  });
});
