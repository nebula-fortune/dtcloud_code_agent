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

function detectLanguage(): AppLanguage {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if ((SUPPORTED_LANGUAGES as readonly string[]).includes(saved ?? "")) {
      return saved as AppLanguage;
    }
  } catch {
    // 本地存储不可用时使用默认语言。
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
  interpolation: { escapeValue: false },
  returnNull: false,
});

document.documentElement.lang = i18n.language;
i18n.on("languageChanged", (language) => {
  document.documentElement.lang = language;
});

export async function changeLanguage(language: AppLanguage): Promise<void> {
  await i18n.changeLanguage(language);
  try {
    localStorage.setItem(STORAGE_KEY, language);
  } catch {
    // 切换仍然生效，仅跳过持久化。
  }
}

export default i18n;
