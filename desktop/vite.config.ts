/// <reference types="vitest" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
    },
  },
  server: {
    port: 1420,
    strictPort: true,
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "es2022",
    minify: "esbuild",
    sourcemap: false,
    chunkSizeWarningLimit: 1500,
    rollupOptions: {
      output: {
        manualChunks(id) {
          // vite 预加载 helper：必须跟随首屏 chunk（vendor），否则 entry 为取它会静态拉入整个 monaco chunk
          if (id.includes("vite/preload-helper")) return "vendor";
          if (!id.includes("node_modules")) return;
          // Monaco 编辑器（最大、首屏延迟加载）
          if (id.includes("node_modules/monaco-editor/esm/vs/editor/")) return "monaco-editor";
          if (id.includes("node_modules/monaco-editor/esm/vs/base/")) return "monaco-base";
          // 终端库（首屏不渲染）
          if (id.includes("node_modules/@xterm/")) return "xterm";
          // React 运行时
          if (/node_modules\/(react|react-dom|scheduler)\//.test(id)) return "vendor";
        },
      },
    },
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    css: false,
  },
});
