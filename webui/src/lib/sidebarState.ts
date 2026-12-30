import type { PersistedStateOptions } from "@dtcloud/shared-ui/shell/storage";
import type { SidebarMode } from "@dtcloud/shared-ui/shell/shellState";
import type { SidebarPanel } from "../types";

export type { SidebarMode };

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
  "automations",
  "subagents",
  // settings 已迁到设置中心模态，不再是侧栏面板；旧持久化值按损坏处理回落默认
  "sessions",
]);

/** 校验 JSON.parse 后的值；不合法返回 null（损坏的本地状态按首次加载处理）。 */
export function parseSidebarStateValue(raw: unknown): SidebarState | null {
  if (!raw || typeof raw !== "object") return null;
  const candidate = raw as { mode?: unknown; panel?: unknown };
  if (
    typeof candidate.mode === "string" &&
    SIDEBAR_MODES.has(candidate.mode as SidebarMode) &&
    typeof candidate.panel === "string" &&
    SIDEBAR_PANELS.has(candidate.panel as SidebarPanel)
  ) {
    return { mode: candidate.mode as SidebarMode, panel: candidate.panel as SidebarPanel };
  }
  return null;
}

/** 兼容旧调用方/测试：接受序列化字符串。新代码走 sidebarPersistence.parse。 */
export function parseSidebarState(saved: string | null): SidebarState | null {
  if (!saved) return null;
  try {
    return parseSidebarStateValue(JSON.parse(saved));
  } catch {
    return null;
  }
}

export function defaultSidebarState(narrow: boolean): SidebarState {
  return { mode: narrow ? "compact" : "full", panel: "explorer" };
}

/** 侧栏持久化配置：首屏窄屏默认 compact、宽屏默认 full（媒体查询决定）。 */
export const sidebarPersistence: PersistedStateOptions<SidebarState> = {
  key: SIDEBAR_STORAGE_KEY,
  parse: parseSidebarStateValue,
  defaultValue: () => defaultSidebarState(window.matchMedia("(max-width: 768px)").matches),
};
