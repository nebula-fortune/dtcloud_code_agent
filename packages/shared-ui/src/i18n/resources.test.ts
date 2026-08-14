import { describe, expect, it } from "vitest";
import zhCN from "./zh-CN.json";
import enUS from "./en-US.json";
import { mergeResources } from "./mergeResources";

/** 递归收集所有叶子节点的 key 路径（点分） */
function collectKeys(value: unknown, prefix = ""): string[] {
  if (value === null || typeof value !== "object") return [];
  return Object.entries(value as Record<string, unknown>).flatMap(([key, child]) => {
    const path = prefix ? `${prefix}.${key}` : key;
    return child !== null && typeof child === "object" ? collectKeys(child, path) : [path];
  });
}

describe("shared-ui i18n resources", () => {
  it("keeps Chinese and English translation keys in sync", () => {
    const zhKeys = new Set(collectKeys(zhCN));
    const enKeys = new Set(collectKeys(enUS));
    const onlyInZh = [...zhKeys].filter((key) => !enKeys.has(key));
    const onlyInEn = [...enKeys].filter((key) => !zhKeys.has(key));
    expect({ onlyInZh, onlyInEn }).toEqual({ onlyInZh: [], onlyInEn: [] });
  });

  it("merges endpoint overrides on top of shared resources", () => {
    const merged = mergeResources(
      { chat: { title: "shared", nested: { a: "shared" } } },
      { chat: { title: "local" }, local: { only: "yes" } },
    );
    expect(merged).toEqual({
      chat: { title: "local", nested: { a: "shared" } },
      local: { only: "yes" },
    });
  });
});
