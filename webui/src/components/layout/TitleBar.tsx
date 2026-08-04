import { Icon } from "../common/Icons";
import type { AppMode } from "../../types";

interface TitleBarProps {
  mode: AppMode;
  onModeChange: (mode: AppMode) => void;
  theme: "dark" | "light";
  onThemeToggle: () => void;
  modeBusy?: boolean;
  model?: string;
  sidebarVisible: boolean;
  onToggleSidebar: () => void;
}

export function TitleBar({ mode, onModeChange, theme, onThemeToggle, model, modeBusy = false, sidebarVisible, onToggleSidebar }: TitleBarProps) {
  return (
    <header className="flex items-center gap-3 px-4 h-12 bg-surface-2 border-b border-border shrink-0 select-none">
      {/* Sidebar toggle (mirrors Ctrl+B) — gives mouse users a visible entry point. */}
      <button
        onClick={onToggleSidebar}
        title="切换侧边栏状态 (Ctrl+B)"
        aria-label="切换侧边栏状态"
        aria-pressed={sidebarVisible}
        className={`p-1.5 rounded transition-colors ${
          sidebarVisible
            ? "text-content bg-surface-3 hover:bg-surface"
            : "text-muted hover:text-content hover:bg-surface-3"
        }`}
      >
        <Icon name="panelLeft" size={18} />
      </button>

      {/* Logo */}
      <div className="flex items-center gap-2 shrink-0">
        <div
          className="w-7 h-7 rounded flex items-center justify-center text-white font-bold text-sm"
          style={{ background: "var(--color-primary)" }}
        >
          D
        </div>
        <span className="text-sm font-bold text-content">DTCloud 编程智能体</span>
      </div>

      {/* Mode toggle */}
      <div className="flex items-center gap-0.5 bg-base rounded p-0.5 ml-2">
        <button
          onClick={() => onModeChange("build")}
          disabled={modeBusy}
          aria-pressed={mode === "build"}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "build"
              ? "text-white"
              : "text-muted hover:text-content"
          }`}
          style={mode === "build" ? { background: "var(--color-success)" } : undefined}
        >
          Build
        </button>
        <button
          onClick={() => onModeChange("plan")}
          disabled={modeBusy}
          aria-pressed={mode === "plan"}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "plan"
              ? "text-white"
              : "text-muted hover:text-content"
          }`}
          style={mode === "plan" ? { background: "var(--color-warning)" } : undefined}
        >
          Plan
        </button>
      </div>

      {/* Model badge */}
      {model && (
        <span className="text-xs px-2 py-0.5 rounded bg-surface-3 text-muted shrink-0">
          {model}
        </span>
      )}

      {/* Theme toggle */}
      <button
        onClick={onThemeToggle}
        className="ml-auto p-1.5 rounded text-muted hover:text-content hover:bg-surface-3 transition-colors"
        title="切换主题"
        aria-label="切换主题"
      >
        <Icon name={theme === "dark" ? "sun" : "moon"} size={18} />
      </button>
    </header>
  );
}
