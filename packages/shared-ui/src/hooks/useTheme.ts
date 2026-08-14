import { useState, useCallback, useEffect } from "react";

type Theme = "dark" | "light" | "system";
type Resolved = "dark" | "light";

const STORAGE_KEY = "dtcloud-theme";

/** 读取系统当前明暗偏好 */
function readSystem(): Resolved {
  if (typeof window !== "undefined" && window.matchMedia) {
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  return "dark";
}

/** 把任意 Theme 解析为最终生效的 dark/light */
function resolve(theme: Theme): Resolved {
  return theme === "system" ? readSystem() : theme;
}

/**
 * 主题 Hook：支持 dark / light / system 三种模式。
 *
 * - `system` 会跟随操作系统的明暗偏好自动切换
 * - 持久化到 localStorage
 * - 初始化时同步设置 data-theme，避免首帧闪烁
 */
export function useTheme() {
  const [theme, setTheme] = useState<Theme>(() => {
    try {
      const saved = localStorage.getItem(STORAGE_KEY) as Theme | null;
      return saved || "dark";
    } catch {
      // localStorage 不可用（隐私模式 / 被禁用）— 走默认主题
      return "dark";
    }
  });

  // 应用到 <html data-theme>；初始也跑一次，避免依赖 effect 的异步闪烁
  const apply = useCallback((t: Theme) => {
    document.documentElement.setAttribute("data-theme", resolve(t));
  }, []);

  // 初次挂载立即应用（同步）
  useEffect(() => {
    apply(theme);
    try {
      localStorage.setItem(STORAGE_KEY, theme);
    } catch {
      // localStorage 不可用，忽略
    }
  }, [theme, apply]);

  // 监听系统主题变化（仅 system 模式下生效）
  useEffect(() => {
    if (theme !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const handler = () => apply("system");
    mq.addEventListener("change", handler);
    return () => mq.removeEventListener("change", handler);
  }, [theme, apply]);

  const toggleTheme = useCallback(() => {
    setTheme((prev) => (prev === "dark" ? "light" : "dark"));
  }, []);

  const setThemeMode = useCallback((t: Theme) => setTheme(t), []);

  return { theme, resolvedTheme: resolve(theme), toggleTheme, setThemeMode };
}
