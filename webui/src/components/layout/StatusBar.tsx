import type { AppMode } from "../../types";

type SidebarMode = "full" | "compact" | "hidden";

interface Props {
  mode: AppMode;
  sidebarMode?: SidebarMode;
  connectionState?: "connecting" | "connected" | "offline";
}

const SIDEBAR_LABEL: Record<SidebarMode, string> = {
  full: "全屏",
  compact: "图标",
  hidden: "隐藏",
};

export function StatusBar({ mode, sidebarMode, connectionState = "connected" }: Props) {
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? "Build" : "Plan";
  const sidebarLabel = sidebarMode ? SIDEBAR_LABEL[sidebarMode] : "图标";

  return (
    <footer className="flex h-6 shrink-0 select-none items-center gap-4 border-t border-border-1 bg-base px-3 text-[11px] text-content-3">
      <span className="flex items-center gap-1.5">
        <span
          className="inline-block h-1.5 w-1.5 rounded-full"
          style={{ background: modeColor }}
        />
        <span className="font-medium text-content-2">{modeLabel}</span>
      </span>

      <span className="hidden sm:inline">侧栏：{sidebarLabel}</span>

      <span className="ml-auto hidden text-content-3 sm:inline">
        {connectionState === "connected" ? "本地服务已连接" : connectionState === "connecting" ? "连接中" : "服务离线"}
      </span>
    </footer>
  );
}
