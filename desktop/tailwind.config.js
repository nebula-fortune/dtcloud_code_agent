/**
 * Tailwind 主题配置。
 *
 * 颜色/字体等设计 token 统一来自 @dtcloud/design-tokens（单一真相源），
 * CSS 变量定义在 packages/design-tokens/globals.css，由 src/styles.css 引入。
 * 主题切换：[data-theme="light"] 覆盖变量值，tailwind class 自动跟随。
 */
import dtcloudConfig from "@dtcloud/design-tokens/tailwind.config";

/** @type {import('tailwindcss').Config} */
export default {
  ...dtcloudConfig,
  content: ["./index.html", "./src/**/*.{jsx,tsx}", "./src/App.tsx"],
};
