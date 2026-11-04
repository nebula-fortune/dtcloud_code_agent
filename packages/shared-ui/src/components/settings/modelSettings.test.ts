import { describe, expect, it } from "vitest";
import { createProvider, hasDuplicateProviderNames, removeProvider, updateProvider } from "./modelSettings";
import type { ModelConfig } from "./modelSettings";

const config = (): ModelConfig => ({
  defaultModel: "deepseek",
  activeModel: "deepseek/deepseek-chat",
  providers: [createProvider("deepseek"), createProvider("qwen")],
});

describe("modelSettings", () => {
  it("creates deterministic custom providers", () => {
    expect(createProvider(undefined, 42).name).toBe("provider-42");
  });

  it("updates providers immutably", () => {
    const original = config();
    const next = updateProvider(original, 1, "model", "qwen-plus");
    expect(next.providers[1]?.model).toBe("qwen-plus");
    expect(original.providers[1]?.model).toBe("qwen-max");
    expect(next.providers).not.toBe(original.providers);
  });

  it("moves the default when its provider is removed", () => {
    const next = removeProvider(config(), 0);
    expect(next.defaultModel).toBe("qwen");
    expect(next.providers).toHaveLength(1);
  });

  it("detects duplicate provider names", () => {
    const providers = config().providers;
    expect(hasDuplicateProviderNames([...providers, { ...providers[0]! }])).toBe(true);
  });
});
