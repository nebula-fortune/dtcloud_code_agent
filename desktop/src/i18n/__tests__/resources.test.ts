import { describe, it, expect } from "vitest";
import { mergeResources } from "@dtcloud/shared-ui/i18n/mergeResources";
import sharedZhCN from "@dtcloud/shared-ui/i18n/zh-CN";
import sharedEnUS from "@dtcloud/shared-ui/i18n/en-US";
// 校验合并后（shared 为底 + 端内覆盖）的最终资源两端语言 key 集合一致，
// 避免某一语言漏 key 导致回退显示 key 本身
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
  const mergedZh = mergeResources(sharedZhCN, zhCN);
  const mergedEn = mergeResources(sharedEnUS, enUS);
  const zhKeys = new Set(collectKeys(mergedZh));
  const enKeys = new Set(collectKeys(mergedEn));

  it("合并后的中文资源有 key", () => {
    expect(zhKeys.size).toBeGreaterThan(0);
  });

  it("合并后的英文资源有 key", () => {
    expect(enKeys.size).toBeGreaterThan(0);
  });

  it("合并后两种语言的 key 集合完全一致（无漏 key）", () => {
    const onlyInZh = [...zhKeys].filter((k) => !enKeys.has(k));
    const onlyInEn = [...enKeys].filter((k) => !zhKeys.has(k));
    expect({ onlyInZh, onlyInEn }).toEqual({ onlyInZh: [], onlyInEn: [] });
  });

  it("端内资源不重复定义 shared 层已有的 key", () => {
    const sharedKeys = new Set(collectKeys(sharedZhCN));
    const duplicates = collectKeys(zhCN).filter((key) => sharedKeys.has(key));
    expect(duplicates).toEqual([]);
  });
});
