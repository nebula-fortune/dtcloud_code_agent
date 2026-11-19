import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { useFocusTrap } from "@dtcloud/shared-ui/hooks/useFocusTrap";
import { lazy, Suspense } from "react";
import { LoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import type { ConfirmOptions } from "@dtcloud/shared-ui/hooks/useConfirm";
import { SidebarPanel, PANELS_WITH_HEADER } from "../panels/SidebarPanel";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import type { SidebarPanel as SidebarPanelType } from "../../types";

// SessionList 自带删除/重命名交互（Menu/ConfirmDialog 依赖链）懒加载出 entry：
// sessions 面板打开时才拉取，与其他侧栏面板同范式。
const SessionList = lazy(() =>
  import("../chat/SessionList").then((m) => ({ default: m.SessionList }))
);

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
  /** 面板草稿脏状态上报（rules/memories 编辑中）：App 据此在切面板/收侧栏前确认。 */
  onPanelDirtyChange?: (dirty: boolean) => void;
  /** 全局快捷键（Ctrl+Shift+F）的搜索聚焦请求，透传给 SessionList。 */
  sessionSearchFocusKey?: number;
  onSessionSearchFocusHandled?: () => void;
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
  onPanelDirtyChange,
  sessionSearchFocusKey,
  onSessionSearchFocusHandled,
}: Props) {
  const { t } = useTranslation();
  const asideRef = useRef<HTMLElement | null>(null);
  // 窄屏抽屉形态（fixed + backdrop）下启用焦点陷阱：打开聚焦首个可聚焦元素、
  // Tab 循环、关闭归还焦点给触发按钮。Esc 关闭走 App 全局快捷键（模态优先级
  // 由 shell reducer 保证），桌面常驻侧栏不截获焦点。
  const isMobile = useMediaQuery("(max-width: 768px)");
  useFocusTrap(asideRef, { active: isMobile });
  // 双横条去重（技术债 §9）：git/rules/memories 自带 PanelHeader，桌面端
  // 壳层不再画自己的标题栏，关闭钮浮动到 PanelHeader 行右侧；移动端抽屉
  // 始终保留完整壳标题栏（关闭途径必须可见，不能只靠 Esc/backdrop）。
  const panelHasOwnHeader = !isMobile && panel !== "sessions" && PANELS_WITH_HEADER.has(panel);
  const closeButton = (
    <button
      onClick={onClose}
      className="grid h-7 w-7 place-items-center rounded text-content-3 transition-colors hover:bg-surface-3 hover:text-content-1"
      aria-label={t("app.closeSidebar")}
    >
      <span aria-hidden="true">×</span>
    </button>
  );
  return (
    <aside
      ref={asideRef}
      className="web-sidebar relative flex w-72 shrink-0 flex-col overflow-hidden border-r border-border-1 bg-surface max-md:w-[min(88vw,340px)]"
      aria-label={t("app.sidebar")}
    >
      {panelHasOwnHeader ? (
        // 面板自带标题行：关闭钮绝对定位浮到右上角（叠在 PanelHeader 的 action 区旁）。
        // 容器 pointer-events-none 让出点击穿透，按钮自身必须恢复 pointer-events，
        // 否则桌面上点不到（jsdom 不模拟 pointer-events，测试需显式断言 class）。
        <div className="pointer-events-none absolute right-2 top-2 z-10">
          <div className="pointer-events-auto">{closeButton}</div>
        </div>
      ) : (
        <div className="flex h-11 shrink-0 items-center justify-between border-b border-border-1 bg-surface-2 px-3">
          <span className="text-xs font-semibold text-content-2">
            {t(`panel.${panel}`)}
          </span>
          {closeButton}
        </div>
      )}
      <div className="flex-1 overflow-y-auto">
        {panel === "sessions" ? (
          <Suspense fallback={<LoadingSkeleton className="p-3 text-xs" message={t("sidebarPanel.loading")} />}>
            <SessionList
              currentSessionId={sessionId ?? ""}
              onSelect={onSelectSession}
              onNewSession={onNewSession}
              refreshKey={sessionRefreshKey}
              onCurrentSessionDeleted={onCurrentSessionDeleted}
              confirm={confirm}
              searchFocusKey={sessionSearchFocusKey}
              onSearchFocusHandled={onSessionSearchFocusHandled}
            />
          </Suspense>
        ) : (
          <SidebarPanel
            panel={panel}
            onInsertContext={onInsertContext}
            onDirtyChange={onPanelDirtyChange}
          />
        )}
      </div>
    </aside>
  );
}
