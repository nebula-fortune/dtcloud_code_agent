import js from "@eslint/js";
import globals from "globals";
import reactHooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

export default tseslint.config(
  // src/types/generated 为 ts-rs 生成物（crates/core/src/agent/types.rs），
  // 不进 lint；漂移由 scripts/check-protocol-schema.mjs 门禁拦截。
  { ignores: ["coverage", "node_modules", "src/types/generated"] },
  {
    extends: [js.configs.recommended, ...tseslint.configs.recommended],
    files: ["**/*.{ts,tsx}"],
    languageOptions: {
      ecmaVersion: 2022,
      globals: globals.browser,
    },
    plugins: { "react-hooks": reactHooks },
    rules: {
      ...reactHooks.configs.recommended.rules,
      // 强制为零的卫生基线开规则（B5）：console 残留与 any 滥用直接报错。
      "no-console": ["error", { allow: ["error", "warn", "debug"] }],
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_" }],
    },
  },
);
