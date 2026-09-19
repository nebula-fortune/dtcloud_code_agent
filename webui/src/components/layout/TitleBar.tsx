import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { formatShortcut } from "@dtcloud/shared-ui/shell/shortcuts";
import { displayShortcut } from "../../lib/shortcuts";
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
  onOpenCommandPalette: () => void;
}

export function TitleBar({ mode, onModeChange, theme, onThemeToggle, model, modeBusy = false, sidebarVisible, onToggleSidebar, onOpenCommandPalette }: TitleBarProps) {
  const { t } = useTranslation();
  return (
    <header className="workspace-titlebar flex h-12 shrink-0 select-none items-center gap-3 border-b border-border-1 bg-surface px-3">
      {/* Sidebar toggle (mirrors Ctrl+B) — gives mouse users a visible entry point. */}
      <Tooltip content={`${t("titleBar.toggleSidebar")} (${formatShortcut("mod+b")})`} side="bottom">
        <button
          onClick={onToggleSidebar}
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
      </Tooltip>

      {/* Logo */}
      <div className="workspace-brand flex items-center gap-2 shrink-0">
        <div className="flex h-7 w-7 items-center justify-center rounded-md bg-brand text-xs font-bold text-white">
          D
        </div>
        {/* 品牌名走 app.name（"DTCode"）——此前硬编码 DTCloud，与 i18n 定义
            和 e2e 语言切换断言不一致（AtomGit CI 未跑过所以一直未暴露）。 */}
        <span className="text-sm font-semibold text-content-1">{t("app.name")}</span>
        <span className="workspace-product text-xs text-content-3">{t("app.product")}</span>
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
          {t("titleBar.build")}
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
          {t("titleBar.plan")}
        </button>
      </div>

      {/* Model badge */}
      {model && (
        <span className="shrink-0 rounded border border-border-1 bg-base px-2 py-0.5 font-mono text-xs text-content-3">
          {model}
        </span>
      )}

      <button
        type="button"
        onClick={onOpenCommandPalette}
        className="global-command mx-auto flex h-8 min-w-0 max-w-md flex-1 items-center gap-2 rounded-md border border-border-1 bg-base px-2.5 text-xs text-content-3 transition-colors hover:border-border-3 hover:text-content-1"
        aria-label={t("commands.title")}
      >
        <Icon name="search" size={15} />
        <span className="truncate">{t("commands.openHint")}</span>
        <kbd className="ml-auto rounded border border-border-1 bg-surface-2 px-1.5 py-0.5 font-mono text-xs text-content-4">{displayShortcut("openPalette")}</kbd>
      </button>

      {/* Theme toggle */}
      <span className="ml-auto inline-flex">
        <Tooltip content={`${t("titleBar.toggleTheme")} (${displayShortcut("toggleTheme")})`} side="bottom">
          <button
            onClick={onThemeToggle}
            className="grid h-8 w-8 place-items-center rounded-md text-content-3 transition-colors hover:bg-surface-3 hover:text-content-1"
            aria-label={t("titleBar.toggleTheme")}
          >
            <Icon name={theme === "dark" ? "sun" : "moon"} size={18} />
          </button>
        </Tooltip>
      </span>

      {/* 窄屏命令面板入口：global-command 搜索条在 ≤768px 隐藏，否则
          面板只能从"更多"列表第 10 项进入（可发现性差）。仅移动端显示。 */}
      <button
        type="button"
        onClick={onOpenCommandPalette}
        className="global-command-mobile grid h-9 w-9 place-items-center rounded-md text-content-3 transition-colors hover:bg-surface-3 hover:text-content-1"
        aria-label={t("commands.title")}
      >
        <Icon name="search" size={18} />
      </button>
    </header>
  );
}
