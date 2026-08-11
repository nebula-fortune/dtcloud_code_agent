import { useEffect, useState } from "react";

export const COMPACT_LAYOUT_MAX_WIDTH = 1099;
const COMPACT_LAYOUT_QUERY = `(max-width: ${COMPACT_LAYOUT_MAX_WIDTH}px)`;

export function isCompactLayout(width: number): boolean {
  return width <= COMPACT_LAYOUT_MAX_WIDTH;
}

export function useResponsiveLayout(): boolean {
  const [compact, setCompact] = useState(() => (
    typeof window === "undefined" ? false : window.matchMedia(COMPACT_LAYOUT_QUERY).matches
  ));

  useEffect(() => {
    const media = window.matchMedia(COMPACT_LAYOUT_QUERY);
    const handleChange = (event: MediaQueryListEvent) => setCompact(event.matches);
    setCompact(media.matches);
    media.addEventListener("change", handleChange);
    return () => media.removeEventListener("change", handleChange);
  }, []);

  return compact;
}
