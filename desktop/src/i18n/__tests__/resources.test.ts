import { describe, it, expect } from "vitest";
// 直接 import json 资源，验证两端 key 集合一致，避免某一语言漏 key 导致回退显示 key 本身
import zhCN from "../zh-CN.json";
import enUS from "../en-US.json";

/** 递归收集所有叶子节点的 key 路径（点分） */
function collectKeys(obj: unknown, prefix = ""): string[] {
  if (obj === null || typeof obj !== "object") return [];
  const out: string[] = [];
  for (const [k, v] of Object.entries(obj as Record<string, unknown>)) {
    const path = prefix ? `${prefix}.${k}` : k;
    if (v !== null && typeof v === "object") {
      out.push(...collectKeys(v, path));
    } else {
      out.push(path);
    }
  }
  return out;
}

describe("i18n 资源一致性", () => {
  const zhKeys = new Set(collectKeys(zhCN));
  const enKeys = new Set(collectKeys(enUS));

  it("中文资源有 key", () => {
    expect(zhKeys.size).toBeGreaterThan(0);
  });

  it("英文资源有 key", () => {
    expect(enKeys.size).toBeGreaterThan(0);
  });

  it("两种语言的 key 集合完全一致（无漏 key）", () => {
    const onlyInZh = [...zhKeys].filter((k) => !enKeys.has(k));
    const onlyInEn = [...enKeys].filter((k) => !zhKeys.has(k));
    expect({ onlyInZh, onlyInEn }).toEqual({ onlyInZh: [], onlyInEn: [] });
  });
});
