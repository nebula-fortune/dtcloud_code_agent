import { useState, useEffect, useCallback, useRef, lazy, Suspense } from "react";
import { useTranslation } from "react-i18next";
import { useKeyboardShortcuts } from "@dtcloud/shared-ui/shell/shortcuts";
import { useInert } from "@dtcloud/shared-ui/hooks/useInert";
import { useConfirm } from "@dtcloud/shared-ui/hooks/useConfirm";
import { ConfirmDialog } from "@dtcloud/shared-ui/components/ConfirmDialog";
import { recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { ToastProvider } from "./components/common/Toast";
import { LoadingSkeleton } from "./components/common/LoadingSkeleton";
import { TitleBar } from "./components/layout/TitleBar";
import { ResizeHandle } from "./components/layout/ResizeHandle";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { BOTTOM_PANEL_CONTENT_ID, BottomPanelBar } from "./components/layout/BottomPanelBar";
import { SidebarHost } from "./components/layout/SidebarHost";
import { BottomPanelHost } from "./components/layout/BottomPanelHost";
import { UpdateBanner } from "./components/layout/UpdateBanner";
import { useAppShell } from "./hooks/useAppShell";
import { useWorkspaceLayout } from "./hooks/useWorkspaceLayout";
import { useEditorTabs } from "./hooks/useEditorTabs";
import { useBottomPanelKeepAlive } from "./hooks/useBottomPanelKeepAlive";
import { useAppUpdate } from "./hooks/useAppUpdate";
// 桌面端聊天面板：懒加载对齐 webui（ChatPanel + markdown 渲染栈是重头，
// 首屏聊天区骨架屏过渡）。desktop 的 chat 面板始终可见，但首开也在
// entry 下载后的并行 chunk 拉取里，体感损耗极小。
const ChatPanel = lazy(() => import("./components/chat/ChatPanel").then(m => ({ default: m.ChatPanel })));
import type { ChangeView } from "./components/chat/ChatPanel";
import { EditorEmptyState } from "./components/editor/EditorEmptyState";
import type { AppCommand } from "./components/panels/CommandPalette";
import type { CodeEditorHandle } from "./components/editor/CodeEditor";

// Monaco 核心、Worker 与语言包均延迟加载；无打开文件时只渲染 EditorEmptyState。
// 其余侧栏/底部面板的懒加载在 SidebarHost / BottomPanelHost。
const loadCodeEditor = () => import("./components/editor/CodeEditor").then(m => ({ default: m.CodeEditor }));
const CodeEditor = lazy(loadCodeEditor);

// 按需模态（命令面板/快捷键说明/未保存确认）懒加载：它们连同 shared overlay
// Modal 只在使用时下载，不占用 entry chunk。CommandPalette 首次打开后常驻
// 挂载（paletteMounted），保证 Modal 的关闭退场动画不被卸载打断。
const CommandPalette = lazy(() => import("./components/panels/CommandPalette").then(m => ({ default: m.CommandPalette })));
const ShortcutsDialog = lazy(() => import("./components/common/ShortcutsDialog").then(m => ({ default: m.ShortcutsDialog })));
const UnsavedChangesDialog = lazy(() => import("./components/common/UnsavedChangesDialog").then(m => ({ default: m.UnsavedChangesDialog })));
// 设置中心：居中模态大窗（窄侧栏放不下设置表单）。与 palette 同款
// lazy + 首开后常驻（settingsMounted）：模态关闭退场动画不被卸载打断。
// （此前为规避 dev HMR 模块图陈旧改为静态引入，代价是 entry +30 KiB 且
// bundle 预算被拱破；HMR 问题改为并退场：关闭时仅置 open=false，不卸载。）
const DesktopSettingsModal = lazy(() => import("./components/settings/DesktopSettingsModal").then(m => ({ default: m.DesktopSettingsModal })));

import { tauriGetProjectPath } from "./lib/tauri";
import type { AppMode, BottomPanelTab, SidebarPanel } from "./types";
import { APP_SHORTCUTS } from "./lib/shortcuts";

function AppContent() {
  const { t } = useTranslation();
  const [mode, setMode] = useState<AppMode>("build");
  const {
    compactLayout,
    activeSidebar,
    setActiveSidebar,
    handlePanelClick,
    toggleSidebar,
    activeBottomPanel,
    setActiveBottomPanel,
    toggleTerminal,
    paletteOpen,
    paletteMode,
    openPalette,
    shortcutsOpen,
    openShortcuts,
    closeModal,
  } = useAppShell();
  const {
    sidebarWidth,
    chatWidth,
    chatVisible,
    bottomPanelHeight,
    resizeSidebar,
    resizeChat,
    resizeBottomPanel,
    toggleChat,
  } = useWorkspaceLayout();
  // 紧凑布局下侧栏是 overlay 抽屉：打开期间背景（编辑器/终端/聊天栏）inert，
  // Tab 不落入被遮盖区域，读屏跳过；与 webui 窄屏抽屉同范式（useInert）。
  // ActivityBar/背板/侧栏本身保持可交互（关抽屉的途径不能被锁死）。
  const editorMainRef = useRef<HTMLElement>(null);
  const chatAsideRef = useRef<HTMLElement>(null);
  const sidebarOverlayOpen = compactLayout && activeSidebar !== null;
  useInert(editorMainRef, sidebarOverlayOpen);
  useInert(chatAsideRef, sidebarOverlayOpen && chatVisible);

  // BrowserPanel → ChatPanel 的消息传递走 ref，避免 setTimeout 时序假设
  const chatSendRef = useRef<((msg: string) => void) | null>(null);
  // CodeEditor 实例句柄：保存命令从这里取 Monaco model 的实时内容。
  const codeEditorRef = useRef<CodeEditorHandle | null>(null);

  const {
    tabs,
    activeTabPath,
    setActiveTabPath,
    revealPosition,
    handleRevealHandled,
    pendingClosePath,
    savingBeforeClose,
    pendingCloseFileName,
    handleFileOpen,
    handleFileSelect,
    handleSearchFileOpen,
    handleTabClose,
    closeActiveTab,
    handleUnsavedResult,
    handleDirty,
    handleSave,
    handleSaveError,
    saveActiveTab,
  } = useEditorTabs({ compactLayout, setActiveSidebar, codeEditorRef });

  const [projectPath, setProjectPath] = useState("");
  const [changeViewFiles, setChangeViewFiles] = useState<string[]>([]);
  // 命令面板懒加载：首次打开后才挂载，之后保留实例（Modal 关闭退场动画依赖挂载存活）
  const [paletteMounted, setPaletteMounted] = useState(false);
  useEffect(() => {
    if (paletteOpen) setPaletteMounted(true);
  }, [paletteOpen]);
  // 设置中心走模态大窗，不进侧栏（侧栏 280px 放不下设置表单）
  const [settingsOpen, setSettingsOpen] = useState(false);
  // 设置懒加载：首次打开后常驻（退场动画 + 二开免 chunk 拉取）
  const [settingsMounted, setSettingsMounted] = useState(false);
  useEffect(() => {
    if (settingsOpen) setSettingsMounted(true);
  }, [settingsOpen]);
  // 终端/审查首次激活后常驻（keep-alive）：切 tab、关面板都不卸载
  const keepAliveVisited = useBottomPanelKeepAlive(activeBottomPanel);
  const { updateInfo, downloadProgress, dismissed: updateDismissed, dismiss: dismissUpdate, applyUpdate } = useAppUpdate();

  useEffect(() => {
    recordPerformanceMetric("app.ready_ms", performance.now(), { surface: "desktop" });
  }, []);

  // 项目根目录：FileExplorer 切换后同步到 StatusBar
  useEffect(() => {
    tauriGetProjectPath().then(setProjectPath).catch(() => {});
  }, []);

  const handleCommand = useCallback(async (command: AppCommand) => {
    if (command === "save") return saveActiveTab();
    if (command === "search" || command === "git") {
      setActiveSidebar(command);
      return;
    }
    if (command === "shortcuts") {
      openShortcuts();
      return;
    }
    if (command === "terminal") {
      setActiveBottomPanel("terminal");
    }
  }, [openShortcuts, saveActiveTab, setActiveBottomPanel, setActiveSidebar]);

  // 全局快捷键：定义与命令面板/说明对话框同源（lib/shortcuts.ts）。
  // Ctrl+S 由 CodeEditor 内 Monaco 绑定处理，不在全局监听里。
  // toggleSidebar 经草稿守卫：rules/memories 编辑中收侧栏会静默丢草稿。
  const { confirm: confirmPanelDraft, state: panelDraftConfirmState, handleResult: handlePanelDraftResult } = useConfirm();
  const [panelDirty, setPanelDirty] = useState(false);
  const onPanelDirtyChange = useCallback((dirty: boolean) => setPanelDirty(dirty), []);
  // 无脏草稿返回 null（调用方走同步快路径，不引入微任务延迟）；有则返回确认 Promise。
  const requestDiscardDraft = useCallback((): Promise<boolean> | null => {
    if (!panelDirty || activeSidebar === null) return null;
    return confirmPanelDraft({
      message: t("common.discardDraftConfirm"),
      confirmText: t("common.discard"),
      danger: true,
    });
  }, [panelDirty, activeSidebar, confirmPanelDraft, t]);
  const runGuarded = useCallback((action: () => void) => {
    const pending = requestDiscardDraft();
    if (pending === null) {
      action();
      return;
    }
    void pending.then((ok) => {
      if (ok) action();
    });
  }, [requestDiscardDraft]);
  const guardedPanelClick = useCallback(
    (panel: SidebarPanel) => runGuarded(() => handlePanelClick(panel)),
    [handlePanelClick, runGuarded],
  );
  const guardedToggleSidebar = useCallback(
    () => runGuarded(toggleSidebar),
    [runGuarded, toggleSidebar],
  );
  const guardedCloseOverlay = useCallback(
    () => runGuarded(() => setActiveSidebar(null)),
    [runGuarded, setActiveSidebar],
  );

  useKeyboardShortcuts(APP_SHORTCUTS, {
    quickOpenFile: () => openPalette("file"),
    openCommandPalette: () => openPalette("command"),
    toggleSidebar: guardedToggleSidebar,
    toggleTerminal,
    closeTab: closeActiveTab,
    closeTabShift: closeActiveTab,
  });

  // BrowserPanel → ChatPanel 消息发送（走 ref，去掉 setTimeout/pendingMessage 双套方案）
  const handleSendToChat = useCallback((msg: string) => {
    chatSendRef.current?.(msg);
  }, []);
  const handleSendReady = useCallback((sendFn: (msg: string) => void) => {
    chatSendRef.current = sendFn;
  }, []);
  const handleOpenChangeView = useCallback((view: ChangeView, files: string[]) => {
    // git 视图落在侧栏 GitPanel，不消费 files；设置它反而污染底部 diff 面板的 scope
    if (view === "git") {
      setActiveSidebar("git");
      return;
    }
    setChangeViewFiles(files);
    setActiveBottomPanel(view);
  }, [setActiveBottomPanel, setActiveSidebar]);

  // 底栏手动选 tab：手动打开 diff/review 视为全工作区视角，
  // 清掉上一轮聊天遗留的 changeViewFiles（点击已激活 tab 的收起由 BottomPanelBar 处理）
  const handleBottomPanelSelect = useCallback((tab: BottomPanelTab) => {
    if (tab === "diff" || tab === "review") setChangeViewFiles([]);
    setActiveBottomPanel(tab);
  }, [setActiveBottomPanel]);

  return (
    <ErrorBoundary name="App">
      <div className="flex h-full flex-col bg-base" data-layout={compactLayout ? "compact" : "comfortable"}>
        <TitleBar
          mode={mode}
          onModeChange={setMode}
          compact={compactLayout}
          onOpenCommandPalette={() => openPalette("command")}
          onToggleChat={toggleChat}
          chatVisible={chatVisible}
        />

        <div className="relative flex min-h-0 flex-1 overflow-hidden">
          <ActivityBar
            activePanel={activeSidebar}
            onPanelClick={(panel) => {
              if (panel === "settings") {
                setSettingsOpen(true);
                return;
              }
              guardedPanelClick(panel);
            }}
          />

          {activeSidebar && (
            <>
              {compactLayout && (
                <button
                  type="button"
                  className="absolute inset-y-0 left-[72px] right-0 z-20 bg-black/45"
                  onClick={guardedCloseOverlay}
                  aria-label={t("app.closeSidebar")}
                />
              )}
              <aside
                className={`${compactLayout ? "absolute inset-y-0 left-[72px] z-30 shadow-[var(--shadow-md)]" : "shrink-0"} panel-enter overflow-hidden border-r border-border bg-surface`}
                style={{ width: compactLayout ? Math.min(sidebarWidth, 280) : sidebarWidth }}
                aria-label={t(`sidebar.${activeSidebar}`)}
                data-testid="sidebar-panel"
              >
                <SidebarHost
                  panel={activeSidebar}
                  onFileOpen={handleFileOpen}
                  onFileIntent={loadCodeEditor}
                  onProjectChange={setProjectPath}
                  onSearchFileOpen={handleSearchFileOpen}
                  onDirtyChange={onPanelDirtyChange}
                />
              </aside>
              {!compactLayout && <ResizeHandle direction="horizontal" onResize={resizeSidebar} />}
            </>
          )}

          {/* 三栏重排：左=活动栏+侧栏，中=AI 对话，右=代码/终端。
              对话是主舞台（对标 Codex app / Cursor 2.0 的 agent-first 布局），
              代码退到右侧作为「查看与审阅」区。 */}
          {chatVisible && (
            <>
              {/* 侧栏与对话之间的拖拽手柄：向左拖 = 对话变宽 */}
              <ResizeHandle direction="horizontal" onResize={resizeChat} />

              {/* AI 聊天面板 */}
              <aside
                ref={chatAsideRef}
                className="bg-surface border-r border-border shrink-0 min-w-0"
                style={{ width: compactLayout ? Math.min(chatWidth, 340) : chatWidth }}
                data-testid="chat-panel"
              >
                <ErrorBoundary name="ChatPanel">
                  <Suspense fallback={<LoadingSkeleton />}>
                    <ChatPanel
                      onSendReady={handleSendReady}
                      onOpenChangeView={handleOpenChangeView}
                      mode={mode}
                      onModeChange={setMode}
                      onClose={toggleChat}
                    />
                  </Suspense>
                </ErrorBoundary>
              </aside>
            </>
          )}

          <main ref={editorMainRef} className="flex min-w-[360px] flex-1 flex-col">
            <ErrorBoundary name="CodeEditor">
              {tabs.length === 0 ? (
                <EditorEmptyState
                  onBrowseFiles={() => setActiveSidebar("explorer")}
                  onQuickOpen={() => openPalette("file")}
                  onOpenTerminal={() => setActiveBottomPanel("terminal")}
                />
              ) : (
                <Suspense fallback={<LoadingSkeleton />}>
                  <CodeEditor
                    ref={codeEditorRef}
                    tabs={tabs}
                    activeTabPath={activeTabPath}
                    onTabSwitch={setActiveTabPath}
                    onTabClose={handleTabClose}
                    onDirty={handleDirty}
                    onSave={handleSave}
                    onSaveError={handleSaveError}
                    revealPosition={revealPosition}
                    onRevealHandled={handleRevealHandled}
                  />
                </Suspense>
              )}
            </ErrorBoundary>

            {/* 底部面板。chrome（手柄/tab 栏）仅在打开时渲染；内容区常驻（keep-alive），
                关闭面板只是高度归零 + display:none，不卸载组件 */}
            {activeBottomPanel && <ResizeHandle direction="vertical" onResize={resizeBottomPanel} />}
            <div
              className={`shrink-0 bg-surface ${activeBottomPanel ? "border-t border-border" : ""}`}
              style={{ height: activeBottomPanel ? bottomPanelHeight : 0 }}
            >
              {activeBottomPanel && (
                <BottomPanelBar
                  activeTab={activeBottomPanel}
                  onSelect={handleBottomPanelSelect}
                  onClose={() => setActiveBottomPanel(null)}
                />
              )}
              <div
                id={BOTTOM_PANEL_CONTENT_ID}
                className={activeBottomPanel ? "h-[calc(100%-2.25rem)]" : "h-0"}
                style={activeBottomPanel ? undefined : { display: "none" }}
              >
                <BottomPanelHost
                  activeTab={activeBottomPanel}
                  keepAliveVisited={keepAliveVisited}
                  changeViewFiles={changeViewFiles}
                  onSendToChat={handleSendToChat}
                />
              </div>
            </div>
          </main>

        </div>

        <StatusBar mode={mode} projectPath={projectPath} />

        <UpdateBanner
          updateInfo={updateInfo}
          downloadProgress={downloadProgress}
          dismissed={updateDismissed}
          onApply={applyUpdate}
          onDismiss={dismissUpdate}
        />

        {paletteMounted && (
          <Suspense fallback={null}>
            <CommandPalette
              open={paletteOpen}
              mode={paletteMode}
              onClose={closeModal}
              onFileSelect={handleFileSelect}
              onCommand={handleCommand}
            />
          </Suspense>
        )}
        {pendingClosePath && (
          <Suspense fallback={null}>
            <UnsavedChangesDialog
              fileName={pendingCloseFileName ?? pendingClosePath}
              saving={savingBeforeClose}
              onResult={handleUnsavedResult}
            />
          </Suspense>
        )}
        {/* 面板草稿守卫的确认框（rules/memories 编辑中切面板/收侧栏） */}
        <ConfirmDialog state={panelDraftConfirmState} onResult={handlePanelDraftResult} />
        {shortcutsOpen && (
          <Suspense fallback={null}>
            <ShortcutsDialog onClose={closeModal} />
          </Suspense>
        )}
        {settingsMounted && (
          <Suspense fallback={null}>
            <DesktopSettingsModal open={settingsOpen} onClose={() => setSettingsOpen(false)} />
          </Suspense>
        )}
      </div>
    </ErrorBoundary>
  );
}

export function App() {
  return (
    <ToastProvider>
      <AppContent />
    </ToastProvider>
  );
}
