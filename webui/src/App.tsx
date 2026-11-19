import { useCallback, useEffect, useRef, useState, Suspense, lazy } from "react";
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
import type { SidebarPanel } from "./types";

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

  // 面板草稿保护：rules/memories 编辑中切面板/收侧栏会卸载组件、静默丢草稿。
  // 面板经 onDirtyChange 上报脏状态，卸载（含切换）时自报 false。
  const [panelDirty, setPanelDirty] = useState(false);
  const onPanelDirtyChange = useCallback((dirty: boolean) => setPanelDirty(dirty), []);
  // 无脏草稿返回 null（调用方走同步快路径，不引入微任务延迟——面板切换
  // 在测试与快捷键路径上都是同步断言/立即生效）；有则返回确认 Promise。
  const requestDiscardDraft = useCallback((): Promise<boolean> | null => {
    if (!panelDirty || shell.sidebarMode !== "full") return null;
    return confirm({
      message: t("common.discardDraftConfirm"),
      confirmText: t("common.discard"),
      danger: true,
    });
  }, [panelDirty, shell.sidebarMode, confirm, t]);
  const runGuarded = useCallback(
    (action: () => void) => {
      const pending = requestDiscardDraft();
      if (pending === null) {
        action();
        return;
      }
      void pending.then((ok) => {
        if (ok) action();
      });
    },
    [requestDiscardDraft],
  );
  const guardedSelectPanel = useCallback(
    (panel: SidebarPanel) => runGuarded(() => actions.selectPanel(panel)),
    [actions, runGuarded],
  );
  const guardedCycleSidebar = useCallback(
    () => runGuarded(actions.cycleSidebar),
    [actions, runGuarded],
  );
  const guardedCollapse = useCallback(
    () => runGuarded(actions.collapseSidebar),
    [actions, runGuarded],
  );

  useEffect(() => {
    recordPerformanceMetric("app.ready_ms", performance.now(), { surface: "webui" });
  }, []);

  const sidebarFull = shell.sidebarMode === "full";
  // 会话搜索快捷键：key 递增触发 SessionList 聚焦，消费后归零避免重复聚焦。
  const [sessionSearchFocusKey, setSessionSearchFocusKey] = useState(0);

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
    toggleSidebar: guardedCycleSidebar,
    newSession: () => void shellActions.handleNewSession(),
    togglePalette: () =>
      shell.modal === "palette" ? actions.closeModal() : actions.openModal("palette"),
    openPalette: () => actions.openModal("palette"),
    toggleTheme,
    // openPanel 而非 selectPanel：已在该面板时不能把侧栏收起，只保证可见并聚焦。
    focusSessionSearch: () => {
      runGuarded(() => actions.openPanel("sessions"));
      setSessionSearchFocusKey((key) => key + 1);
    },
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
            onToggleSidebar={guardedCycleSidebar}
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
                guardedSelectPanel(panel);
              }}
              onChatClick={guardedCollapse}
              onOpenCommandPalette={() => actions.openModal("palette")}
            />
          ) : null
        }
        sidebarBackdrop={
          <button className="mobile-sidebar-backdrop" onClick={guardedCollapse} aria-label={t("app.closeSidebar")} />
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
              onClose={guardedCollapse}
              onCurrentSessionDeleted={() => void shellActions.handleNewSession()}
              confirm={confirm}
              onPanelDirtyChange={onPanelDirtyChange}
              sessionSearchFocusKey={sessionSearchFocusKey}
              onSessionSearchFocusHandled={() => setSessionSearchFocusKey(0)}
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
