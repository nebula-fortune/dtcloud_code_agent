/**
 * Tailwind 主题配置。
 *
 * 自定义颜色/字体映射到 CSS 变量（定义在 src/styles.css 的 :root）。
 * 支持主题切换：[data-theme="light"] 覆盖变量值，tailwind class 自动跟随。
 */
const theme = {
  extend: {
    colors: {
      base: "var(--bg-base)",
      surface: "var(--bg-surface)",
      "surface-2": "var(--color-surface-2)",
      "surface-3": "var(--bg-tertiary)",
      border: "var(--border)",
      content: "var(--text-primary)",
      "content-2": "var(--text-secondary)",
      muted: "var(--text-muted)",
      primary: {
        DEFAULT: "var(--color-primary)",
        light: "var(--color-primary-light)",
      },
      success: "var(--color-success)",
      danger: "var(--color-danger)",
      warning: "var(--color-warning)",
      info: "var(--color-info)",
    },
    fontFamily: {
      sans: "var(--font-sans)",
      mono: "var(--font-mono)",
    },
  },
};

/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{jsx,tsx}", "./src/App.tsx"],
  theme,
};
