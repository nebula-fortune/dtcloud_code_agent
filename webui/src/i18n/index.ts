import { createAppI18n } from "@dtcloud/shared-ui/i18n/createAppI18n";
import zhCN from "./zh-CN.json";
import enUS from "./en-US.json";

export { SUPPORTED_LANGUAGES, DEFAULT_LANGUAGE } from "@dtcloud/shared-ui/i18n/createAppI18n";
export type { AppLanguage } from "@dtcloud/shared-ui/i18n/createAppI18n";

// 浏览器端：document.lang 跟随当前语言（无障碍/字体选择依据）。
const { i18n, changeLanguage } = createAppI18n({ zhCN, enUS, syncDocumentLang: true });

export { changeLanguage };
export default i18n;
