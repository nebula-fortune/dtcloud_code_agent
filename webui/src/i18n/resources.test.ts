import { describe, expect, it } from "vitest";
import { mergeResources } from "@dtcloud/shared-ui/i18n/mergeResources";
import sharedZhCN from "@dtcloud/shared-ui/i18n/zh-CN";
import sharedEnUS from "@dtcloud/shared-ui/i18n/en-US";
import zhCN from "./zh-CN.json";
import enUS from "./en-US.json";

function collectKeys(value: unknown, prefix = ""): string[] {
  if (value === null || typeof value !== "object") return [];
  return Object.entries(value as Record<string, unknown>).flatMap(([key, child]) => {
    const path = prefix ? `${prefix}.${key}` : key;
    return child !== null && typeof child === "object" ? collectKeys(child, path) : [path];
  });
}

describe("WebUI i18n resources", () => {
  it("keeps Chinese and English translation keys in sync", () => {
    expect(new Set(collectKeys(enUS))).toEqual(new Set(collectKeys(zhCN)));
  });

  it("keeps merged (shared + local) resources in sync across languages", () => {
    const mergedZh = mergeResources(sharedZhCN, zhCN);
    const mergedEn = mergeResources(sharedEnUS, enUS);
    expect(new Set(collectKeys(mergedEn))).toEqual(new Set(collectKeys(mergedZh)));
  });

  it("does not duplicate keys already owned by the shared layer", () => {
    const sharedKeys = new Set(collectKeys(sharedZhCN));
    const duplicates = collectKeys(zhCN).filter((key) => sharedKeys.has(key));
    expect(duplicates).toEqual([]);
  });
});
