import i18next, { type i18n as I18nInstance } from "i18next";
import { initReactI18next } from "react-i18next";
import sharedZhCN from "./zh-CN.json";
import sharedEnUS from "./en-US.json";
import { mergeResources } from "./mergeResources";

export const SUPPORTED_LANGUAGES = ["zh-CN", "en-US"] as const;
export type AppLanguage = (typeof SUPPORTED_LANGUAGES)[number];
export const DEFAULT_LANGUAGE: AppLanguage = "zh-CN";

/** 语言偏好在 localStorage 的持久化键——两端必须共用同一个键。 */
const STORAGE_KEY = "dtcloud-language";

/** 读取持久化的语言偏好；存储不可用或值非法时回退默认语言。 */
export function detectPersistedLanguage(): AppLanguage {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if ((SUPPORTED_LANGUAGES as readonly string[]).includes(saved ?? "")) {
      return saved as AppLanguage;
    }
  } catch {
    // 本地存储不可用（隐私模式）— 走默认。
  }
  return DEFAULT_LANGUAGE;
}

export interface AppI18nOptions {
  /** 端内独有资源层，覆盖合并到 shared canonical 键之上。 */
  zhCN: Record<string, unknown>;
  enUS: Record<string, unknown>;
  /** 是否把 document.documentElement.lang 与当前语言保持同步（浏览器端）。 */
  syncDocumentLang?: boolean;
}

export interface AppI18n {
  i18n: I18nInstance;
  /** 切换语言并持久化；供设置面板调用。 */
  changeLanguage: (language: AppLanguage) => Promise<void>;
}

/**
 * 两端共用的 i18n 初始化器：shared canonical 键为底、端内层覆盖合并，
 * 语言检测/持久化统一走同一 localStorage 键，防止两端初始化逻辑漂移。
 */
export function createAppI18n(options: AppI18nOptions): AppI18n {
  const i18n = i18next;
  void i18n.use(initReactI18next).init({
    resources: {
      "zh-CN": { translation: mergeResources(sharedZhCN, options.zhCN) },
      "en-US": { translation: mergeResources(sharedEnUS, options.enUS) },
    },
    lng: detectPersistedLanguage(),
    fallbackLng: DEFAULT_LANGUAGE,
    interpolation: {
      // React 已经做了 XSS 防护，关掉 i18next 自己的转义。
      escapeValue: false,
    },
    returnNull: false,
  });

  if (options.syncDocumentLang) {
    document.documentElement.lang = i18n.language;
    i18n.on("languageChanged", (language) => {
      document.documentElement.lang = language;
    });
  }

  const changeLanguage = async (language: AppLanguage): Promise<void> => {
    await i18n.changeLanguage(language);
    try {
      localStorage.setItem(STORAGE_KEY, language);
    } catch {
      // 切换仍然生效，仅跳过持久化。
    }
  };

  return { i18n, changeLanguage };
}
