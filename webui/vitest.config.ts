import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": resolve(__dirname, "src"),
    },
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    css: true,
    coverage: {
      provider: "v8",
      reporter: ["text", "json-summary", "html"],
      include: [
        "src/App.tsx",
        "src/components/chat/**/*.{ts,tsx}",
        "src/components/common/ErrorBoundary.tsx",
        "src/components/layout/ActivityBar.tsx",
        "src/components/panels/SettingsPanel.tsx",
        "src/components/panels/SearchPanel.tsx",
        "src/components/panels/PerformanceDiagnostics.tsx",
        "src/hooks/**/*.{ts,tsx}",
        "src/lib/**/*.ts",
      ],
      exclude: ["src/**/*.test.{ts,tsx}", "src/**/__tests__/**"],
      thresholds: {
        statements: 75,
        branches: 65,
        functions: 55,
        lines: 75,
      },
    },
  },
});
