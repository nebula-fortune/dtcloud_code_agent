import "@testing-library/jest-dom";
import { configure } from "@testing-library/react";
import { vi } from "vitest";

// findBy*/waitFor 默认只等 1s，是按空闲机器定的。门禁在满载机器上跑时，等
// 懒加载分块（如 FileExplorer 的新建对话框）1s 不够——2026-12-04 本机 CI
// watcher 的 quality:full 实爆 FileExplorer.test.tsx:69。放到 4s：仍低于
// vitest 默认 5s 的单测上限，失败时保留 testing-library 的可读报错；放宽只
// 延长失败判定上限，不改变通过语义（同 playwright.config.ts 的 expect 超时）。
configure({ asyncUtilTimeout: 4000 });

// 全局 mock react-i18next：t() 返回 key 本身（或插值后的字符串），
// 让测试可以断言 i18n key 而不绑定具体文案。
vi.mock("react-i18next", () => {
  // t 必须是稳定引用：真实 react-i18next 的 t 在同语言下身份不变，
  // 组件 effect 依赖 t（如 shared SearchPanel 的搜索防抖）在测试中也不应反复重跑。
  // 简单插值：把 {{key}} 占位符替换为传入参数。测试场景下足够用。
  const t = (key: string, params?: Record<string, unknown>) => {
    if (!params) return key;
    let result = key;
    for (const [k, v] of Object.entries(params)) {
      result = result.replace(new RegExp(`{{${k}}}`, "g"), String(v));
    }
    return result;
  };
  return {
    useTranslation: () => ({
      t,
      i18n: { language: "zh-CN", changeLanguage: vi.fn() },
      ready: true,
    }),
    withTranslation: () => (Component: unknown) => Component,
    initReactI18next: { type: "3rdParty", init: () => {} },
  };
});
