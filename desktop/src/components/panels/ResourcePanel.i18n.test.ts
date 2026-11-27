import { describe, expect, it } from "vitest";
import zhCN from "./resources-i18n-zh-CN.json";
import enUS from "./resources-i18n-en-US.json";

/** 递归收集叶子节点的 key 路径（点分）。 */
function collectKeys(value: unknown, prefix = ""): string[] {
  if (value === null || typeof value !== "object") return [];
  return Object.entries(value as Record<string, unknown>).flatMap(([key, child]) => {
    const path = prefix ? `${prefix}.${key}` : key;
    return child !== null && typeof child === "object"
      ? collectKeys(child, path)
      : [path];
  });
}

// 懒注册的资源不在 i18n/__tests__/resources.test.ts 的静态校验范围内（那个测试
// 只看 desktop/src/i18n/*.json），所以在这里钉住两种语言的 key 集合一致。
describe("resources panel i18n (lazy)", () => {
  it("has identical keys in zh-CN and en-US, namespaced under resources", () => {
    const zh = collectKeys(zhCN).sort();
    const en = collectKeys(enUS).sort();
    expect(zh.length).toBeGreaterThan(0);
    expect(en).toEqual(zh);
    expect(zh.every((key) => key.startsWith("resources."))).toBe(true);
  });
});
