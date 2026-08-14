import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { mergeResources } from "@dtcloud/shared-ui/i18n/mergeResources";
import sharedZhCN from "@dtcloud/shared-ui/i18n/zh-CN";
import sharedEnUS from "@dtcloud/shared-ui/i18n/en-US";
import zhCN from "./zh-CN.json";
import enUS from "./en-US.json";

export const SUPPORTED_LANGUAGES = ["zh-CN", "en-US"] as const;
export type AppLanguage = (typeof SUPPORTED_LANGUAGES)[number];
export const DEFAULT_LANGUAGE: AppLanguage = "zh-CN";

const STORAGE_KEY = "dtcloud-language";

/** 读取持久化的语言偏好，无则回退默认 */
function detectLanguage(): AppLanguage {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved && (SUPPORTED_LANGUAGES as readonly string[]).includes(saved)) {
      return saved as AppLanguage;
    }
  } catch {
    // localStorage 不可用（隐私模式）— 走默认
  }
  return DEFAULT_LANGUAGE;
}

void i18n.use(initReactI18next).init({
  resources: {
    // shared-ui 的 canonical 键为底，端内独有分组覆盖合并。
    "zh-CN": { translation: mergeResources(sharedZhCN, zhCN) },
    "en-US": { translation: mergeResources(sharedEnUS, enUS) },
  },
  lng: detectLanguage(),
  fallbackLng: DEFAULT_LANGUAGE,
  interpolation: {
    // React 已经做了 XSS 防护，关掉 i18next 自己的转义
    escapeValue: false,
  },
  returnNull: false,
});

/**
 * 切换语言并持久化。供 SettingsPanel / useLanguage 调用。
 */
export async function changeLanguage(lang: AppLanguage): Promise<void> {
  await i18n.changeLanguage(lang);
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    // localStorage 不可用，忽略
  }
}

export default i18n;
