import { createAppI18n } from "@dtcloud/shared-ui/i18n/createAppI18n";
import zhCN from "./zh-CN.json";
import enUS from "./en-US.json";

export { SUPPORTED_LANGUAGES, DEFAULT_LANGUAGE } from "@dtcloud/shared-ui/i18n/createAppI18n";
export type { AppLanguage } from "@dtcloud/shared-ui/i18n/createAppI18n";

const { i18n, changeLanguage } = createAppI18n({ zhCN, enUS });

export { changeLanguage };
export default i18n;
