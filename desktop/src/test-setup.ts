import "@testing-library/jest-dom";
import { vi } from "vitest";

// 全局 mock react-i18next：t() 返回 key 本身（或插值后的字符串），
// 让测试可以断言 i18n key 而不绑定具体文案。
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    // 简单插值：把 {{key}} 占位符替换为传入参数。测试场景下足够用。
    t: (key: string, params?: Record<string, unknown>) => {
      if (!params) return key;
      let result = key;
      for (const [k, v] of Object.entries(params)) {
        result = result.replace(new RegExp(`{{${k}}}`, "g"), String(v));
      }
      return result;
    },
    i18n: { language: "zh-CN", changeLanguage: vi.fn() },
    ready: true,
  }),
  withTranslation: () => (Component: unknown) => Component,
  initReactI18next: { type: "3rdParty", init: () => {} },
}));
