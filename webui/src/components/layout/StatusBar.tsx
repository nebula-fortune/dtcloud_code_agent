import type { AppMode, SidebarPanel } from "../../types";

interface Props {
  mode: AppMode;
  activeSidebar?: SidebarPanel | null;
  showBottomPanel?: boolean;
  onToggleBottomPanel?: () => void;
}

export function StatusBar({ mode, activeSidebar, showBottomPanel }: Props) {
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? "Build" : "Plan";

  return (
    <footer className="flex items-center gap-3 px-3 h-7 bg-surface-2 border-t border-border-1 text-xs text-content-4 shrink-0 select-none">
      <span className="flex items-center gap-1.5">
        <span
          className="inline-block w-2 h-2 rounded-full"
          style={{ background: modeColor, boxShadow: `0 0 6px ${modeColor}` }}
        />
        <span className="text-content-2 font-medium">{modeLabel}</span>
      </span>

      <span className="border-l border-border-1 h-3" />

      <span className="hidden md:inline">Ctrl+B {activeSidebar ? "Sidebar" : "Explorer"}</span>
      <span className="hidden md:inline">Ctrl+J {showBottomPanel ? "Panel" : "Terminal"}</span>
      <span className="hidden md:inline">Ctrl+P Commands</span>

      <span className="ml-auto text-content-4 hidden sm:inline">DTCloud Code Agent</span>
    </footer>
  );
}
