import { useEffect, useState } from "react";

/**
 * 响应式媒体查询 hook：跟随窗口变化。jsdom/旧浏览器没有 matchMedia 时按 false。
 * （移动端断点 "(max-width: 768px)" 与 collapseOnMobile/sidebar 默认值共用同一约定。）
 */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia(query).matches
      : false,
  );

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return undefined;
    const mql = window.matchMedia(query);
    setMatches(mql.matches);
    const onChange = (event: MediaQueryListEvent) => setMatches(event.matches);
    mql.addEventListener?.("change", onChange);
    return () => mql.removeEventListener?.("change", onChange);
  }, [query]);

  return matches;
}
