import { useTranslation } from "react-i18next";
import type { AppMode } from "../../types";

type SidebarMode = "full" | "compact" | "hidden";

interface Props {
  mode: AppMode;
  sidebarMode?: SidebarMode;
  connectionState?: "connecting" | "connected" | "offline";
}

export function StatusBar({ mode, sidebarMode, connectionState = "connected" }: Props) {
  const { t } = useTranslation();
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? "Build" : "Plan";
  const sidebarLabel = t(`status.${sidebarMode ?? "compact"}`);

  return (
    <footer className="flex h-6 shrink-0 select-none items-center gap-4 border-t border-border-1 bg-base px-3 text-xs text-content-3 max-md:hidden">
      <span className="flex items-center gap-1.5">
        <span
          className="inline-block h-1.5 w-1.5 rounded-full"
          style={{ background: modeColor }}
        />
        <span className="font-medium text-content-2">{modeLabel}</span>
      </span>

      <span className="hidden sm:inline">{t("status.sidebar", { mode: sidebarLabel })}</span>

      <span className="ml-auto hidden text-content-3 sm:inline">
        {t(`status.${connectionState}`)}
      </span>
    </footer>
  );
}
