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
        "src/components/chat/**/*.{ts,tsx}",
        "src/components/layout/ActivityBar.tsx",
        "src/hooks/**/*.{ts,tsx}",
        "src/lib/**/*.ts",
      ],
      exclude: ["src/**/*.test.{ts,tsx}", "src/**/__tests__/**"],
      thresholds: {
        statements: 70,
        branches: 60,
        functions: 50,
        lines: 70,
      },
    },
  },
});
