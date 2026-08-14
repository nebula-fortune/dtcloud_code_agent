import dtcloudConfig from "@dtcloud/design-tokens/tailwind.config";

/** @type {import('tailwindcss').Config} */
export default {
  ...dtcloudConfig,
  // 必须包含 shared-ui 源文件：聊天组件的 Tailwind 类只在 shared-ui 中出现，
  // 漏扫会导致 sr-only 等类不生成（移动端 file input 可见、布局被撑宽）。
  content: [
    "./index.html",
    "./src/**/*.{jsx,tsx}",
    "./src/App.tsx",
    "../packages/shared-ui/src/**/*.{ts,tsx}",
  ],
};
