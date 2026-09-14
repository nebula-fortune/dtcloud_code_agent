import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { useFocusTrap } from "@dtcloud/shared-ui/hooks/useFocusTrap";
import type { ConfirmOptions } from "@dtcloud/shared-ui/hooks/useConfirm";
import { SessionList } from "../chat/SessionList";
import { SidebarPanel } from "../panels/SidebarPanel";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import type { SidebarPanel as SidebarPanelType } from "../../types";

interface Props {
  panel: SidebarPanelType;
  sessionId: string | null;
  sessionRefreshKey: number;
  onSelectSession: (id: string) => void;
  onNewSession: () => void;
  onInsertContext: (path: string) => void;
  onClose: () => void;
  /** 当前会话被删除后的兑底（通常是新建会话）。 */
  onCurrentSessionDeleted: () => void;
  /** App 层确认对话框注入（最终渲染在 AppModals 的懒加载壳里）。 */
  confirm: (options: ConfirmOptions) => Promise<boolean>;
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
  onCurrentSessionDeleted,
  confirm,
}: Props) {
  const { t } = useTranslation();
  const asideRef = useRef<HTMLElement | null>(null);
  // 窄屏抽屉形态（fixed + backdrop）下启用焦点陷阱：打开聚焦首个可聚焦元素、
  // Tab 循环、关闭归还焦点给触发按钮。Esc 关闭走 App 全局快捷键（模态优先级
  // 由 shell reducer 保证），桌面常驻侧栏不截获焦点。
  const isMobile = useMediaQuery("(max-width: 768px)");
  useFocusTrap(asideRef, { active: isMobile });
  return (
    <aside
      ref={asideRef}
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
            onCurrentSessionDeleted={onCurrentSessionDeleted}
            confirm={confirm}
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
