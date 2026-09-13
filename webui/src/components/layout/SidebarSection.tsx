import { useTranslation } from "react-i18next";
import { SessionList } from "../chat/SessionList";
import { SidebarPanel } from "../panels/SidebarPanel";
import type { SidebarPanel as SidebarPanelType } from "../../types";

interface Props {
  panel: SidebarPanelType;
  sessionId: string | null;
  sessionRefreshKey: number;
  onSelectSession: (id: string) => void;
  onNewSession: () => void;
  onInsertContext: (path: string) => void;
  onClose: () => void;
}

/** 侧栏容器：标题栏 + 会话列表/面板内容。sessions 面板走 SessionList，其余走 SidebarPanel dispatcher。 */
export function SidebarSection({
  panel,
  sessionId,
  sessionRefreshKey,
  onSelectSession,
  onNewSession,
  onInsertContext,
  onClose,
}: Props) {
  const { t } = useTranslation();
  return (
    <aside
      className="web-sidebar flex w-72 shrink-0 flex-col overflow-hidden border-r border-border-1 bg-surface max-md:w-[min(88vw,340px)]"
      aria-label={t("app.sidebar")}
    >
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-border-1 bg-surface-2 px-3">
        <span className="text-xs font-semibold text-content-2">
          {t(`panel.${panel}`)}
        </span>
        <button
          onClick={onClose}
          className="grid h-7 w-7 place-items-center rounded text-content-3 transition-colors hover:bg-surface-3 hover:text-content-1"
          aria-label={t("app.closeSidebar")}
        >
          <span aria-hidden="true">×</span>
        </button>
      </div>
      <div className="flex-1 overflow-y-auto">
        {panel === "sessions" ? (
          <SessionList
            currentSessionId={sessionId ?? ""}
            onSelect={onSelectSession}
            onNewSession={onNewSession}
            refreshKey={sessionRefreshKey}
          />
        ) : (
          <SidebarPanel
            panel={panel}
            onInsertContext={onInsertContext}
          />
        )}
      </div>
    </aside>
  );
}
