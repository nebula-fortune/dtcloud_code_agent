import { useEffect, useRef, Suspense, lazy } from "react";
import { useTranslation } from "react-i18next";
import { recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";
import { useTheme } from "@dtcloud/shared-ui/hooks/useTheme";
import { useInert } from "@dtcloud/shared-ui/hooks/useInert";
import { useConfirm } from "@dtcloud/shared-ui/hooks/useConfirm";
import { ShellLayout } from "@dtcloud/shared-ui/shell/ShellLayout";
import { useKeyboardShortcuts } from "@dtcloud/shared-ui/shell/shortcuts";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { ToastProvider } from "./components/common/Toast";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { MainSection } from "./components/layout/MainSection";
import { SidebarSection } from "./components/layout/SidebarSection";
import { AppModals } from "./components/layout/AppModals";
import { useSession } from "./hooks/useSession";
import { useAppShell } from "./hooks/useAppShell";
import { useAppShellActions } from "./hooks/useAppShellActions";
import { useAppMode } from "./hooks/useAppMode";
import { useBottomPanelHeight } from "./hooks/useBottomPanel";
import { useMediaQuery } from "./hooks/useMediaQuery";
import { APP_SHORTCUTS } from "./lib/shortcuts";

// BottomPanel 懒加载：tab 栏/共享面板原语/HTTP 适配层移出 entry chunk
const BottomPanel = lazy(() =>
  import("./components/layout/BottomPanel").then((m) => ({ default: m.BottomPanel }))
);

// 壳状态机（侧栏三态 full/compact/hidden + 底部 tab + 模态）与持久化在 useAppShell；
// 业务动作（会话切换/变更视图/草稿注入）在 useAppShellActions。
export function App() {
  return (
    <ToastProvider>
      <AppShell />
    </ToastProvider>
  );
}

function AppShell() {
  const { t } = useTranslation();
  const { state: shell, actions } = useAppShell();
  const { resolvedTheme, toggleTheme } = useTheme();
  const { sessionId, startNew, setSession, error: sessionError, connectionState, retryNow } = useSession();
  const { mode, modeBusy, handleModeChange } = useAppMode(sessionId);
  const { height: bottomHeight, resize: resizeBottom } = useBottomPanelHeight();
  const shellActions = useAppShellActions({ actions, startNew, setSession });
  // App 层唯一确认对话框（会话删除等）：confirm 下发到面板，
  // 渲染集中在 AppModals 的懒加载壳里（ConfirmDialog 不进 entry chunk）。
  const { confirm, state: confirmState, handleResult } = useConfirm();

  useEffect(() => {
    recordPerformanceMetric("app.ready_ms", performance.now(), { surface: "webui" });
  }, []);

  const sidebarFull = shell.sidebarMode === "full";

  // 窄屏侧栏是 fixed 抽屉：打开期间背景主区 inert（不可聚焦/读屏跳过），
  // 焦点陷阱与焦点归还由 SidebarSection 的 useFocusTrap 负责。
  const isMobile = useMediaQuery("(max-width: 768px)");
  const mobileDrawerOpen = sidebarFull && isMobile;
  // 抽屉打开期间背景主区 inert（不可聚焦/读屏跳过），
  // 焦点陷阱与焦点归还由 SidebarSection 的 useFocusTrap 负责。
  const mainRef = useRef<HTMLDivElement>(null);
  useInert(mainRef, mobileDrawerOpen);

  // Esc 优先级由 shell reducer 保证：模态打开 → 只关模态（绝不动侧栏）；否则 full → compact。
  // 快捷键对话框打开时其 focus trap 也会收到 Esc 并调 closeModal（幂等 no-op）。
  useKeyboardShortcuts(APP_SHORTCUTS, {
    toggleSidebar: actions.cycleSidebar,
    newSession: () => void shellActions.handleNewSession(),
    togglePalette: () =>
      shell.modal === "palette" ? actions.closeModal() : actions.openModal("palette"),
    openPalette: () => actions.openModal("palette"),
    toggleTheme,
    escape: actions.escape,
  });

  return (
    <ErrorBoundary>
      <ShellLayout
        contentInert={shell.modal !== null}
        titleBar={
          <TitleBar
            mode={mode}
            onModeChange={handleModeChange}
            modeBusy={modeBusy}
            theme={resolvedTheme}
            onThemeToggle={toggleTheme}
            sidebarVisible={sidebarFull}
            onToggleSidebar={actions.cycleSidebar}
            onOpenCommandPalette={() => actions.openModal("palette")}
          />
        }
        activityBar={
          shell.sidebarMode !== "hidden" ? (
            // 不用 key 强制重建：切换面板仅更新 props，高亮由各按钮的
            // aria-pressed/条件 class 驱动，键盘焦点得以保留。
            <ActivityBar
              activePanel={sidebarFull ? shell.activePanel : null}
              onPanelClick={(panel) => {
                // 设置走居中模态大窗，不进侧栏（窄侧栏放不下设置表单）
                if (panel === "settings") {
                  actions.openModal("settings");
                  return;
                }
                actions.selectPanel(panel);
              }}
              onChatClick={actions.collapseSidebar}
              onOpenCommandPalette={() => actions.openModal("palette")}
            />
          ) : null
        }
        sidebarBackdrop={
          <button className="mobile-sidebar-backdrop" onClick={actions.collapseSidebar} aria-label={t("app.closeSidebar")} />
        }
        sidebar={
          sidebarFull ? (
            <SidebarSection
              panel={shell.activePanel}
              sessionId={sessionId}
              sessionRefreshKey={shellActions.sessionRefreshKey}
              onSelectSession={shellActions.selectSession}
              onNewSession={() => void shellActions.handleNewSession()}
              onInsertContext={shellActions.insertFileContext}
              onClose={actions.collapseSidebar}
              onCurrentSessionDeleted={() => void shellActions.handleNewSession()}
              confirm={confirm}
            />
          ) : null
        }
        main={
          <div ref={mainRef} className="flex min-h-0 min-w-0 flex-1">
            <MainSection
              sessionId={sessionId}
              connectionState={connectionState}
              sessionError={sessionError}
              onRetry={retryNow}
              draftRequest={shellActions.draftRequest}
              onNewSession={startNew}
              onSessionBranched={shellActions.handleSessionBranched}
              onOpenChangeView={shellActions.handleOpenChangeView}
            />
          </div>
        }
        bottomPanel={
          shell.bottomTab ? (
            <Suspense fallback={null}>
              <BottomPanel
                activeTab={shell.bottomTab}
                changeViewFiles={shellActions.changeViewFiles}
                onSelect={shellActions.handleBottomSelect}
                onClose={actions.closeBottom}
                height={bottomHeight}
                onResize={resizeBottom}
              />
            </Suspense>
          ) : null
        }
        statusBar={<StatusBar mode={mode} sidebarMode={shell.sidebarMode} connectionState={connectionState} />}
        overlays={
          <AppModals
            modal={shell.modal}
            onClose={actions.closeModal}
            onNewSession={() => void shellActions.handleNewSession()}
            onToggleTheme={toggleTheme}
            onToggleSidebar={actions.cycleSidebar}
            onShowShortcuts={() => actions.openModal("shortcuts")}
            confirmState={confirmState}
            onConfirmResult={handleResult}
          />
        }
      />
    </ErrorBoundary>
  );
}
