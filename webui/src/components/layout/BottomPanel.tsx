import { lazy, Suspense, useRef, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { PanelTabBar } from "@dtcloud/shared-ui/components/panels/PanelTabBar";
import type { IconName } from "@dtcloud/shared-ui/components/Icons";
import { LoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import { httpDiffTransport, httpReviewTransport } from "../../lib/panelApi";
import { BOTTOM_PANEL_MIN_HEIGHT, bottomPanelMaxHeight, type BottomPanelTab } from "../../hooks/useBottomPanel";

const DiffPanel = lazy(() =>
  import("@dtcloud/shared-ui/components/panels/DiffPanel").then((m) => ({ default: m.DiffPanel })),
);
const ReviewPanel = lazy(() =>
  import("@dtcloud/shared-ui/components/panels/ReviewPanel").then((m) => ({ default: m.ReviewPanel })),
);

interface BottomPanelProps {
  activeTab: BottomPanelTab;
  /** 聊天"查看变更"入口传入的本轮文件（手动打开时由 App 清空为全工作区视角） */
  changeViewFiles: string[];
  onSelect: (tab: BottomPanelTab) => void;
  onClose: () => void;
  height: number;
  onResize: (delta: number) => void;
}

const TABS: ReadonlyArray<{ id: BottomPanelTab; labelKey: string; icon: IconName }> = [
  { id: "diff", labelKey: "panel.diff", icon: "diff" },
  { id: "review", labelKey: "panel.review", icon: "review" },
];

/** 垂直拖拽手柄：向上拖增高（delta = 上一次 Y - 当前 Y）。
 *  水平分隔条按 ARIA window splitter 惯例用 Up/Down 键盘调整（步进 16px）。 */
function VerticalResizeHandle({ height, onResize }: { height: number; onResize: (delta: number) => void }) {
  const { t } = useTranslation();
  const lastYRef = useRef<number | null>(null);
  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation="horizontal"
      aria-label={t("app.bottomPanelResize")}
      aria-valuenow={height}
      aria-valuemin={BOTTOM_PANEL_MIN_HEIGHT}
      aria-valuemax={bottomPanelMaxHeight()}
      className="h-1 shrink-0 cursor-row-resize bg-border transition-colors hover:bg-brand"
      onKeyDown={(e) => {
        if (e.key === "ArrowUp") {
          e.preventDefault();
          onResize(16);
        } else if (e.key === "ArrowDown") {
          e.preventDefault();
          onResize(-16);
        }
      }}
      onPointerDown={(e) => {
        lastYRef.current = e.clientY;
        (e.target as HTMLElement).setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        if (lastYRef.current === null) return;
        onResize(lastYRef.current - e.clientY);
        lastYRef.current = e.clientY;
      }}
      onPointerUp={() => { lastYRef.current = null; }}
    />
  );
}

/**
 * webui 常驻底部面板（diff/审查），向 desktop 底部面板形态对齐。
 * 宽屏为可拖拽调高的常规布局；窄屏（<md）以全屏 sheet 覆盖主区
 * （高度经 CSS 变量下发，避免 inline height 压过移动端 h-full）。
 */
export function BottomPanel({
  activeTab,
  changeViewFiles,
  onSelect,
  onClose,
  height,
  onResize,
}: BottomPanelProps) {
  const { t } = useTranslation();
  return (
    <>
      <VerticalResizeHandle height={height} onResize={onResize} />
      <div
        style={{ "--bp-height": `${height}px` } as CSSProperties}
        className="flex shrink-0 flex-col border-t border-border bg-surface md:h-[var(--bp-height)] max-md:fixed max-md:inset-x-0 max-md:bottom-0 max-md:top-11 max-md:z-30 max-md:h-auto max-md:border-0"
      >
        <PanelTabBar
          tabs={TABS.map(({ id, labelKey, icon }) => ({ id, label: t(labelKey), icon }))}
          activeTab={activeTab}
          // VSCode 惯例：点击已激活 tab 收起；键盘导航经过已激活 tab 不收起
          onTabClick={(tab) => (tab === activeTab ? onClose() : onSelect(tab))}
          onSelect={onSelect}
          onClose={onClose}
          ariaLabel={t("app.bottomPanel")}
          panelId="webui-bottom-panel-content"
          closeLabel={t("app.closeBottomPanel")}
        />
        <div id="webui-bottom-panel-content" className="min-h-0 flex-1">
          <Suspense fallback={<LoadingSkeleton className="h-full" message={t("sidebarPanel.loading")} />}>
            {activeTab === "diff" && (
              // 接受/撤销本轮（stage/discard）在 webui 同样可用
              <DiffPanel transport={httpDiffTransport} preferredPaths={changeViewFiles} enableTurnActions />
            )}
            {activeTab === "review" && (
              <ReviewPanel transport={httpReviewTransport} paths={changeViewFiles} />
            )}
          </Suspense>
        </div>
      </div>
    </>
  );
}
