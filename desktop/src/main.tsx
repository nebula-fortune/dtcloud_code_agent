import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./i18n";
import "./styles.css";

// 启动前同步设置主题，避免首帧闪烁。
// localStorage 在隐私模式/被禁用/配额满时会抛 SecurityError，必须 try/catch 兜底，
// 否则 createRoot 永不执行 → 白屏。
let savedTheme = "dark";
try {
  savedTheme = localStorage.getItem("dtcloud-theme") || "dark";
} catch {
  // localStorage 不可用 — 走默认主题
}
const resolvedTheme = savedTheme === "system"
  ? (window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light")
  : savedTheme;
document.documentElement.setAttribute("data-theme", resolvedTheme);

createRoot(document.getElementById("app")!).render(
  <StrictMode>
    <App />
  </StrictMode>
);
