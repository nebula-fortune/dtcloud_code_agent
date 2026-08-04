import type { SidebarPanel } from "../types";

export type SidebarMode = "full" | "compact" | "hidden";
export type SidebarState = { mode: SidebarMode; panel: SidebarPanel };

export const SIDEBAR_STORAGE_KEY = "dtcloud-code.sidebar.v1";

const SIDEBAR_MODES = new Set<SidebarMode>(["full", "compact", "hidden"]);
const SIDEBAR_PANELS = new Set<SidebarPanel>([
  "explorer",
  "search",
  "git",
  "skills",
  "rules",
  "memories",
  "mcp",
  "tools",
  "settings",
  "sessions",
]);

export function parseSidebarState(saved: string | null): SidebarState | null {
  if (!saved) return null;
  try {
    const parsed: unknown = JSON.parse(saved);
    if (!parsed || typeof parsed !== "object") return null;
    const candidate = parsed as { mode?: unknown; panel?: unknown };
    if (
      typeof candidate.mode === "string" &&
      SIDEBAR_MODES.has(candidate.mode as SidebarMode) &&
      typeof candidate.panel === "string" &&
      SIDEBAR_PANELS.has(candidate.panel as SidebarPanel)
    ) {
      return { mode: candidate.mode as SidebarMode, panel: candidate.panel as SidebarPanel };
    }
  } catch {
    // 损坏的本地状态按首次加载处理。
  }
  return null;
}

export function defaultSidebarState(narrow: boolean): SidebarState {
  return { mode: narrow ? "compact" : "full", panel: "explorer" };
}
