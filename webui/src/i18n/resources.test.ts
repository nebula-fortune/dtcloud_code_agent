import { describe, expect, it } from "vitest";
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
});
