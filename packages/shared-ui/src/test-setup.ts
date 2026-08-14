import "@testing-library/jest-dom";
import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import zhCN from "./i18n/zh-CN.json";
import enUS from "./i18n/en-US.json";

// 共享组件测试直接用 canonical 资源初始化 i18n，断言真实中文文案（与 webui 一致）。
void i18n.use(initReactI18next).init({
  resources: {
    "zh-CN": { translation: zhCN },
    "en-US": { translation: enUS },
  },
  lng: "zh-CN",
  fallbackLng: "zh-CN",
  interpolation: { escapeValue: false },
  returnNull: false,
});
