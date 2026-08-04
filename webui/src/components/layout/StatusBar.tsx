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
    <footer className="flex items-center gap-3 px-3 h-7 bg-surface-2 border-t border-border-1 text-xs text-content-4 shrink-0 select-none">
      <span className="flex items-center gap-1.5">
        <span
          className="inline-block w-2 h-2 rounded-full"
          style={{ background: modeColor, boxShadow: `0 0 6px ${modeColor}` }}
        />
        <span className="text-content-2 font-medium">{modeLabel}</span>
        <span className="hidden sm:inline">· {mode === "build" ? "可修改代码" : "仅制定方案"}</span>
      </span>

      <span className="border-l border-border-1 h-3" />

      <span className="hidden md:inline">Ctrl+B 侧栏 ({sidebarLabel})</span>
      <span className="hidden md:inline">Ctrl+P 命令</span>

      <span className="ml-auto text-content-4 hidden sm:inline">
        {connectionState === "connected" ? "本地服务已连接" : connectionState === "connecting" ? "连接中" : "服务离线"}
      </span>
    </footer>
  );
}
