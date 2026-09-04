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
    watch: {
      // Windows 上 Rust 编译产物（target/debug/deps/*.dll）写入期间被文件锁占用，
      // chokidar 对其建 watch 会抛 EBUSY 并拖垮 dev server；Rust 侧改动由 tauri CLI 自行监听。
      ignored: ["**/src-tauri/**"],
    },
  },
  optimizeDeps: {
    // 懒加载 Monaco 时避免开发服务器首次发现深层依赖后触发整页重载。
    include: ["monaco-editor/esm/vs/editor/editor.api"],
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "es2022",
    minify: "esbuild",
    sourcemap: false,
    chunkSizeWarningLimit: 800,
    rollupOptions: {
      output: {
        manualChunks(id) {
          // vite 预加载 helper：必须跟随首屏 chunk（vendor），否则 entry 为取它会静态拉入整个 monaco chunk
          if (id.includes("vite/preload-helper")) return "vendor";
          if (!id.includes("node_modules")) return;
          // Monaco 编辑器按职责拆分，避免单个 1.5MB+ chunk 阻塞解析。
          if (id.includes("node_modules/monaco-editor/esm/vs/editor/contrib/")) return "monaco-contrib";
          if (id.includes("node_modules/monaco-editor/esm/vs/editor/standalone/")) return "monaco-standalone";
          if (id.includes("node_modules/monaco-editor/esm/vs/editor/browser/")) return "monaco-browser";
          if (id.includes("node_modules/monaco-editor/esm/vs/editor/common/")) return "monaco-common";
          if (id.includes("node_modules/monaco-editor/esm/vs/editor/")) return "monaco-editor";
          if (id.includes("node_modules/monaco-editor/esm/vs/base/")) return "monaco-base";
          if (id.includes("node_modules/monaco-editor/esm/vs/platform/")) return "monaco-platform";
          // 终端库（首屏不渲染）
          if (id.includes("node_modules/@xterm/")) return "xterm";
          // Markdown 解析与净化仅由聊天、审查等内容面板使用。
          if (id.includes("node_modules/marked/") || id.includes("node_modules/dompurify/")) return "markdown-runtime";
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
    coverage: {
      provider: "v8",
      reporter: ["text", "json-summary", "html"],
      include: [
        "src/components/chat/**/*.{ts,tsx}",
        "src/components/common/**/*.{ts,tsx}",
        "src/components/panels/{CommandPalette,DiffPanel,FileExplorer,GitPanel,PanelPrimitives,ReviewPanel,SearchPanel,TasksPanel}.tsx",
        "src/components/settings/SettingsPerformanceSection.tsx",
        "src/hooks/useChat.ts",
        "src/hooks/useAppUpdate.ts",
        "src/hooks/useResponsiveLayout.ts",
        "src/lib/{chatEvents,markdown,path,utils}.ts",
        "src/components/settings/modelSettings.ts",
      ],
      exclude: ["src/**/*.test.{ts,tsx}", "src/**/__tests__/**"],
      thresholds: {
        statements: 75,
        branches: 65,
        functions: 65,
        lines: 75,
      },
    },
  },
});
