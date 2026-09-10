import { useState, useEffect, useCallback, Suspense, lazy, type SetStateAction } from "react";
import { useTranslation } from "react-i18next";
import { recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { ToastProvider } from "./components/common/Toast";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { useTheme } from "@dtcloud/shared-ui/hooks/useTheme";
import { useSession } from "./hooks/useSession";
import { fetchMode, setMode as persistMode } from "./lib/api";
import {
  defaultSidebarState,
  parseSidebarState,
  SIDEBAR_STORAGE_KEY,
  type SidebarState,
} from "./lib/sidebarState";
import { SessionList } from "./components/chat/SessionList";
import { CommandPalette } from "./components/layout/CommandPalette";
import { ShortcutsDialog } from "./components/common/ShortcutsDialog";
import { SidebarPanel } from "./components/panels/SidebarPanel";
import { useBottomPanel } from "./hooks/useBottomPanel";
import type { ChangeView } from "@dtcloud/shared-ui/components/chat/ChatPanel";
import type { SidebarPanel as SidebarPanelType, AppMode } from "./types";

const ChatPanel = lazy(() =>
  import("./components/chat/ChatPanel").then((m) => ({ default: m.ChatPanel }))
);
// BottomPanel 懒加载：tab 栏/共享面板原语/HTTP 适配层移出 entry chunk
const BottomPanel = lazy(() =>
  import("./components/layout/BottomPanel").then((m) => ({ default: m.BottomPanel }))
);

// ── 侧边栏三态模式 ──
// `full`    = ActivityBar + 侧栏内容都显示
// `compact` = 只显示 ActivityBar(图标列),侧栏折叠
// `hidden`  = ActivityBar 与侧栏都隐藏(最大化聊天区)
// Ctrl+B 循环 full → compact → hidden → full;Esc 从 full 收起到 compact。
function loadSidebarState(): SidebarState {
  try {
    const parsed = parseSidebarState(localStorage.getItem(SIDEBAR_STORAGE_KEY));
    if (parsed) return parsed;
  } catch {
    /* localStorage 不可用(隐私模式/配额满)→ 走默认 */
  }
  // 首次加载:媒体查询决定。窄屏默认 compact,宽屏默认 full。
  return defaultSidebarState(window.matchMedia("(max-width: 768px)").matches);
}

function saveSidebarState(s: SidebarState) {
  try {
    localStorage.setItem(SIDEBAR_STORAGE_KEY, JSON.stringify(s));
  } catch {
    /* 写入失败不致命,内存态仍生效 */
  }
}

export function App() {
  return (
    <ToastProvider>
      <AppShell />
    </ToastProvider>
  );
}

function AppShell() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [mode, setMode] = useState<AppMode>("build");
  const [modeBusy, setModeBusy] = useState(false);
  const [sidebar, setSidebarRaw] = useState<SidebarState>(loadSidebarState);
  const [sessionRefreshKey, setSessionRefreshKey] = useState(0);
  const [showCommandPalette, setShowCommandPalette] = useState(false);
  const [showShortcuts, setShowShortcuts] = useState(false);
  const [draftRequest, setDraftRequest] = useState<{ id: number; text: string } | null>(null);
  // 聊天"查看变更/代码审查"入口传入的本轮文件；手动打开底部面板时清空
  //（手动入口 = 全工作区视角）
  const [changeViewFiles, setChangeViewFiles] = useState<string[]>([]);
  const bottomPanel = useBottomPanel();
  const { resolvedTheme, toggleTheme } = useTheme();
  const { sessionId, startNew, setSession, error: sessionError, connectionState, retryNow } = useSession();

  useEffect(() => {
    recordPerformanceMetric("app.ready_ms", performance.now(), { surface: "webui" });
  }, []);

  // setSidebar 包装:任何修改都同步落到 localStorage(显式切换会被持久化)。
  const setSidebar = useCallback((updater: SetStateAction<SidebarState>) => {
    setSidebarRaw((prev) => {
      const next = typeof updater === "function" ? updater(prev) : updater;
      saveSidebarState(next);
      return next;
    });
  }, []);

  const sidebarFull = sidebar.mode === "full";

  useEffect(() => {
    if (!sessionId) return;
    let cancelled = false;
    fetchMode(sessionId)
      .then((m) => {
        if (!cancelled) setMode(m);
      })
      .catch(() => {
        // 拉取失败保留当前 mode（不重置界面状态），并提示显示可能与服务端不一致。
        if (!cancelled) toast(t("app.modeFetchError"), "error");
      });
    return () => {
      cancelled = true;
    };
  }, [sessionId, t, toast]);

  const handleModeChange = async (next: AppMode) => {
    if (!sessionId || next === mode || modeBusy) return;
    setModeBusy(true);
    try {
      setMode(await persistMode(sessionId, next));
    } catch (error) {
      toast(error instanceof Error ? error.message : t("app.modeError"), "error");
    } finally {
      setModeBusy(false);
    }
  };

  // Ctrl+B 循环:full → compact → hidden → full。
  const cycleSidebarMode = useCallback(() => {
    setSidebar((prev) => ({
      panel: prev.panel,
      mode: prev.mode === "full" ? "compact" : prev.mode === "compact" ? "hidden" : "full",
    }));
  }, [setSidebar]);

  // Esc 收起:full → compact;compact/hidden 已是收态,no-op。
  const collapseSidebar = useCallback(() => {
    setSidebar((prev) => (prev.mode === "full" ? { ...prev, mode: "compact" } : prev));
  }, [setSidebar]);

  // 点 ActivityBar 图标:已在 full + 同面板 → 收到 compact;否则切到该面板(full)。
  const selectPanel = useCallback((panel: SidebarPanelType) => {
    setSidebar((prev) =>
      prev.mode === "full" && prev.panel === panel
        ? { panel, mode: "compact" }
        : { panel, mode: "full" }
    );
  }, [setSidebar]);

  const insertFileContext = (path: string) => {
    setDraftRequest({ id: Date.now(), text: t("app.fileContext", { path }) });
    if (window.matchMedia("(max-width: 768px)").matches) collapseSidebar();
  };

  // 聊天 turn 摘要里的"查看变更/代码审查/提交记录"入口：
  // git 落侧栏 Git 面板；diff/review 落底部面板并带本轮文件 scope。
  const handleOpenChangeView = useCallback((view: ChangeView, files: string[]) => {
    if (view === "git") {
      setSidebar((prev) => ({ panel: "git", mode: "full" }));
      return;
    }
    setChangeViewFiles(files);
    bottomPanel.setActiveTab(view);
  }, [bottomPanel, setSidebar]);

  // 底栏手动选 tab：手动打开 diff/review 视为全工作区视角，清掉上一轮 scope；
  // 再次点击已激活 tab 收起面板。
  const handleBottomSelect = useCallback((tab: "diff" | "review") => {
    setChangeViewFiles([]);
    bottomPanel.setActiveTab((active) => (active === tab ? null : tab));
  }, [bottomPanel]);

  const selectSession = (id: string) => {
    setSession(id);
    if (window.matchMedia("(max-width: 768px)").matches) collapseSidebar();
  };

  const handleNewSession = useCallback(async () => {
    if (await startNew()) setSessionRefreshKey((k) => k + 1);
  }, [startNew]);

  const handleSessionBranched = useCallback((id: string) => {
    setSession(id);
    setSessionRefreshKey((key) => key + 1);
    toast(t("app.branchCreated"), "success");
  }, [setSession, t, toast]);

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key === "b") {
        e.preventDefault();
        cycleSidebarMode();
      }
      if (mod && e.key.toLowerCase() === "n") {
        e.preventDefault();
        void handleNewSession();
      }
      if (mod && e.key === "p") {
        e.preventDefault();
        setShowCommandPalette((p) => !p);
      }
      if (mod && e.key === "k") {
        e.preventDefault();
        setShowCommandPalette(true);
      }
      // Ctrl+T 切换明暗主题（与命令面板里标注的快捷键一致）。
      if (mod && e.key === "t") {
        e.preventDefault();
        toggleTheme();
      }
      if (e.key === "Escape") {
        // Esc 优先级：命令面板 > 快捷键对话框（各自 trap 也会关）> 收起侧栏。
        // 模态打开时绝不作用侧栏，避免“关对话框同时收起侧栏”。
        if (showCommandPalette) {
          setShowCommandPalette(false);
        } else if (!showShortcuts) {
          collapseSidebar();
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [handleNewSession, cycleSidebarMode, collapseSidebar, showCommandPalette, showShortcuts, toggleTheme]);

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full bg-base">
        <TitleBar
          mode={mode}
          onModeChange={handleModeChange}
          modeBusy={modeBusy}
          theme={resolvedTheme}
          onThemeToggle={toggleTheme}
          sidebarVisible={sidebarFull}
          onToggleSidebar={cycleSidebarMode}
          onOpenCommandPalette={() => setShowCommandPalette(true)}
        />

        <div className="flex flex-1 min-h-0">
          {sidebar.mode !== "hidden" && (
            // 不用 key 强制重建：切换面板仅更新 props，高亮由各按钮的
            // aria-pressed/条件 class 驱动，键盘焦点得以保留。
            <ActivityBar
              activePanel={sidebarFull ? sidebar.panel : null}
              onPanelClick={selectPanel}
              onChatClick={collapseSidebar}
            />
          )}

          {sidebarFull && (
            <>
            <button className="mobile-sidebar-backdrop" onClick={collapseSidebar} aria-label={t("app.closeSidebar")} />
            <aside
              className="web-sidebar flex w-72 shrink-0 flex-col overflow-hidden border-r border-border-1 bg-surface max-md:w-[min(88vw,340px)]"
              aria-label={t("app.sidebar")}
            >
              <div className="flex h-11 shrink-0 items-center justify-between border-b border-border-1 bg-surface-2 px-3">
                <span className="text-xs font-semibold text-content-2">
                  {t(`panel.${sidebar.panel}`)}
                </span>
                <button
                  onClick={collapseSidebar}
                  className="grid h-7 w-7 place-items-center rounded text-content-3 transition-colors hover:bg-surface-3 hover:text-content-1"
                  aria-label={t("app.closeSidebar")}
                >
                  <span aria-hidden="true">×</span>
                </button>
              </div>
              <div className="flex-1 overflow-y-auto">
                {sidebar.panel === "sessions" ? (
                  <SessionList
                    currentSessionId={sessionId ?? ""}
                    onSelect={selectSession}
                    onNewSession={handleNewSession}
                    refreshKey={sessionRefreshKey}
                  />
                ) : (
                  <SidebarPanel
                    panel={sidebar.panel}
                    onInsertContext={insertFileContext}
                  />
                )}
              </div>
            </aside>
            </>
          )}

          <main className="flex flex-1 min-w-0 min-h-0 flex-col">
            {connectionState !== "connected" && (
              <div className="connection-banner" role="status">
                <span className={`connection-indicator ${connectionState}`} />
                <span className="min-w-0 flex-1">
                  {connectionState === "connecting" ? t("app.connecting") : (sessionError || t("app.offline"))}
                </span>
                <button type="button" onClick={retryNow} disabled={connectionState === "connecting"}>
                  {t("app.retryNow")}
                </button>
              </div>
            )}
            <div className="flex-1 min-h-0 flex">
              <Suspense fallback={
                <div className="flex-1 flex items-center justify-center text-content-3 text-sm">{t("app.loadingChat")}</div>
              }>
                <ChatPanel
                  key={sessionId ?? "loading"}
                  sessionId={sessionId ?? ""}
                  onNewSession={startNew}
                  onSessionBranched={handleSessionBranched}
                  draftRequest={draftRequest}
                  connected={connectionState === "connected" && !!sessionId}
                  onOpenChangeView={handleOpenChangeView}
                />
              </Suspense>
            </div>

            {bottomPanel.activeTab && (
              <Suspense fallback={null}>
                <BottomPanel
                  activeTab={bottomPanel.activeTab}
                  changeViewFiles={changeViewFiles}
                  onSelect={handleBottomSelect}
                  onClose={bottomPanel.close}
                  height={bottomPanel.height}
                  onResize={bottomPanel.resize}
                />
              </Suspense>
            )}

          </main>
        </div>

        <StatusBar
          mode={mode}
          sidebarMode={sidebar.mode}
          connectionState={connectionState}
        />

        {showCommandPalette && (
          <CommandPalette
            onClose={() => setShowCommandPalette(false)}
            onNewSession={handleNewSession}
            onToggleTheme={toggleTheme}
            onToggleSidebar={cycleSidebarMode}
            onShowShortcuts={() => setShowShortcuts(true)}
            onClearChat={() => toast(t("app.clearHint"), "info")}
          />
        )}
        {showShortcuts && <ShortcutsDialog onClose={() => setShowShortcuts(false)} />}
      </div>
    </ErrorBoundary>
  );
}
