import { useTranslation } from "react-i18next";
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
  const { t } = useTranslation();
  return (
    <header className="flex h-11 shrink-0 select-none items-center gap-3 border-b border-border-1 bg-surface px-3">
      {/* Sidebar toggle (mirrors Ctrl+B) — gives mouse users a visible entry point. */}
      <button
        onClick={onToggleSidebar}
        title={t("titleBar.toggleSidebar")}
        aria-label={t("titleBar.toggleSidebarState")}
        aria-pressed={sidebarVisible}
        className={`grid h-8 w-8 place-items-center rounded-md transition-colors ${
          sidebarVisible
            ? "bg-surface-3 text-content-1"
            : "text-content-3 hover:bg-surface-3 hover:text-content-1"
        }`}
      >
        <Icon name="panelLeft" size={18} />
      </button>

      {/* Logo */}
      <div className="flex items-center gap-2 shrink-0">
        <div className="flex h-6 w-6 items-center justify-center rounded-md border border-border-1 bg-base text-xs font-semibold text-brand">
          D
        </div>
        <span className="text-sm font-semibold text-content-1">{t("app.name")}</span>
      </div>

      {/* Mode toggle */}
      <div className="ml-1 flex items-center gap-0.5 rounded-md border border-border-1 bg-base p-0.5" role="group" aria-label={t("titleBar.agentMode")}>
        <button
          onClick={() => onModeChange("build")}
          disabled={modeBusy}
          aria-pressed={mode === "build"}
          className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
            mode === "build"
              ? "bg-surface-3 text-content-1"
              : "text-content-3 hover:text-content-1"
          }`}
        >
          Build
        </button>
        <button
          onClick={() => onModeChange("plan")}
          disabled={modeBusy}
          aria-pressed={mode === "plan"}
          className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
            mode === "plan"
              ? "bg-surface-3 text-content-1"
              : "text-content-3 hover:text-content-1"
          }`}
        >
          Plan
        </button>
      </div>

      {/* Model badge */}
      {model && (
        <span className="shrink-0 rounded border border-border-1 bg-base px-2 py-0.5 font-mono text-[11px] text-content-3">
          {model}
        </span>
      )}

      {/* Theme toggle */}
      <button
        onClick={onThemeToggle}
        className="ml-auto grid h-8 w-8 place-items-center rounded-md text-content-3 transition-colors hover:bg-surface-3 hover:text-content-1"
        title={t("titleBar.toggleTheme")}
        aria-label={t("titleBar.toggleTheme")}
      >
        <Icon name={theme === "dark" ? "sun" : "moon"} size={18} />
      </button>
    </header>
  );
}
