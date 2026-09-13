import { beforeEach, describe, expect, it, vi } from "vitest";
import { rulesTransport } from "./rulesTransport";
import { tauriCreateRule, tauriDeleteRule, tauriListRules, tauriSaveRule } from "./tauri";

vi.mock("./tauri", () => ({
  tauriListRules: vi.fn(),
  tauriCreateRule: vi.fn(),
  tauriSaveRule: vi.fn(),
  tauriDeleteRule: vi.fn(),
}));

describe("rulesTransport", () => {
  beforeEach(() => vi.clearAllMocks());

  it("透传 list 结果（含 source 字段）", async () => {
    const rules = [{ path: "/p/AGENTS.md", name: "AGENTS.md", source: "project" as const, content: "x" }];
    vi.mocked(tauriListRules).mockResolvedValue(rules);
    await expect(rulesTransport.list()).resolves.toEqual(rules);
  });

  it("create/save/delete 映射到对应 Tauri 命令", async () => {
    vi.mocked(tauriCreateRule).mockResolvedValue(undefined);
    vi.mocked(tauriSaveRule).mockResolvedValue(undefined);
    vi.mocked(tauriDeleteRule).mockResolvedValue(undefined);

    await rulesTransport.create("n", "c");
    await rulesTransport.save("/p/AGENTS.md", "c2");
    await rulesTransport.delete("/p/AGENTS.md");

    expect(tauriCreateRule).toHaveBeenCalledWith("n", "c");
    expect(tauriSaveRule).toHaveBeenCalledWith("/p/AGENTS.md", "c2");
    expect(tauriDeleteRule).toHaveBeenCalledWith("/p/AGENTS.md");
  });
});
