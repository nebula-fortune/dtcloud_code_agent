import { useState, useEffect, useCallback, useRef, lazy, Suspense } from "react";
import type { MouseEvent as ReactMouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { ToastProvider } from "./components/common/Toast";
import { useToast } from "./components/common/useToast";
import { LoadingSkeleton } from "./components/common/LoadingSkeleton";
import { UnsavedChangesDialog, type UnsavedChangesResult } from "./components/common/UnsavedChangesDialog";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { ChatPanel, type ChangeView } from "./components/chat/ChatPanel";
import { FileExplorer } from "./components/panels/FileExplorer";
import { EditorEmptyState } from "./components/editor/EditorEmptyState";
import { CommandPalette, type AppCommand } from "./components/panels/CommandPalette";
import type { CodeEditorHandle } from "./components/editor/CodeEditor";

// 非默认面板：懒加载，减少首屏包体积（FileExplorer / ChatPanel 为默认视图，保持同步加载）
// CodeEditor 携带约 3.2MB 的 Monaco 代码块，首次打开文件时才加载；无打开文件时渲染 EditorEmptyState
const CodeEditor = lazy(() => import("./components/editor/CodeEditor").then(m => ({ default: m.CodeEditor })));
const SearchPanel = lazy(() => import("./components/panels/SearchPanel").then(m => ({ default: m.SearchPanel })));
const GitPanel = lazy(() => import("./components/panels/GitPanel").then(m => ({ default: m.GitPanel })));
const SkillsPanel = lazy(() => import("./components/panels/SkillsPanel").then(m => ({ default: m.SkillsPanel })));
const RulesPanel = lazy(() => import("./components/panels/RulesPanel").then(m => ({ default: m.RulesPanel })));
const MemoriesPanel = lazy(() => import("./components/panels/MemoriesPanel").then(m => ({ default: m.MemoriesPanel })));
const McpPanel = lazy(() => import("./components/panels/McpPanel").then(m => ({ default: m.McpPanel })));
const SpecPanel = lazy(() => import("./components/panels/SpecPanel").then(m => ({ default: m.SpecPanel })));
const RemotePanel = lazy(() => import("./components/panels/RemotePanel").then(m => ({ default: m.RemotePanel })));
const DTCloudPanel = lazy(() => import("./components/panels/DTCloudPanel").then(m => ({ default: m.DTCloudPanel })));
const SettingsPanel = lazy(() => import("./components/panels/SettingsPanel").then(m => ({ default: m.SettingsPanel })));
const TerminalPanel = lazy(() => import("./components/panels/TerminalPanel").then(m => ({ default: m.TerminalPanel })));
const DiffPanel = lazy(() => import("./components/panels/DiffPanel").then(m => ({ default: m.DiffPanel })));
const ReviewPanel = lazy(() => import("./components/panels/ReviewPanel").then(m => ({ default: m.ReviewPanel })));
const SoloPanel = lazy(() => import("./components/panels/SoloPanel").then(m => ({ default: m.SoloPanel })));
const TasksPanel = lazy(() => import("./components/panels/TasksPanel").then(m => ({ default: m.TasksPanel })));
const AgentPanel = lazy(() => import("./components/panels/AgentPanel").then(m => ({ default: m.AgentPanel })));
const BrowserPanel = lazy(() => import("./components/panels/BrowserPanel").then(m => ({ default: m.BrowserPanel })));
const FigmaPanel = lazy(() => import("./components/panels/FigmaPanel").then(m => ({ default: m.FigmaPanel })));

import { tauriReadFile, tauriWriteFile, checkForUpdate, downloadAndInstallUpdate, type UpdateInfo, type UpdateProgress } from "./lib/tauri";
import { formatError, getLanguage } from "./lib/utils";
import type { SidebarPanel, BottomPanelTab, AppMode, EditorTab } from "./types";
import { pathBasename } from "./lib/path";

// 更新检查节流：6 小时内不重复请求服务端
const UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
const UPDATE_CHECK_STORAGE_KEY = "dtcloud-last-update-check";
// 启动后延迟自动检查（毫秒），避免阻塞首屏渲染
const UPDATE_CHECK_DELAY_MS = 3000;

const SAVE_ERR_MSG_KEY = "app.saveFailed";

// 底部面板 tab 配置（模块级仅保留 id + labelKey，文案在组件内用 t() 渲染）
const BOTTOM_PANEL_TABS: ReadonlyArray<{ id: BottomPanelTab; labelKey: string }> = [
  { id: "terminal", labelKey: "panel.bottom.terminal" },
  { id: "diff", labelKey: "panel.bottom.diff" },
  { id: "review", labelKey: "panel.bottom.review" },
  { id: "solo", labelKey: "panel.bottom.solo" },
  { id: "tasks", labelKey: "panel.bottom.tasks" },
  { id: "agent", labelKey: "panel.bottom.agent" },
  { id: "browser", labelKey: "panel.bottom.browser" },
  { id: "figma", labelKey: "panel.bottom.figma" },
];

// 侧边栏标题 i18n key（模块级）
const SIDEBAR_TITLE_KEYS: Record<SidebarPanel, string> = {
  explorer: "sidebar.explorer",
  search: "sidebar.search",
  git: "sidebar.git",
  skills: "sidebar.skills",
  rules: "sidebar.rules",
  memories: "sidebar.memories",
  dtcloud: "sidebar.dtcloud",
  mcp: "sidebar.mcp",
  spec: "sidebar.spec",
  remote: "sidebar.remote",
  settings: "sidebar.settings",
};

// 面板拖拽调整大小的手柄：horizontal = 左右拖（列宽），vertical = 上下拖（行高）
function ResizeHandle({ onResize, direction }: { onResize: (delta: number) => void; direction: "horizontal" | "vertical" }) {
  const { t } = useTranslation();
  const startRef = useRef(0);

  const handleMouseDown = useCallback((e: ReactMouseEvent) => {
    e.preventDefault();
    const startPos = direction === "horizontal" ? e.clientX : e.clientY;
    startRef.current = startPos;

    const handleMouseMove = (e: globalThis.MouseEvent) => {
      const current = direction === "horizontal" ? e.clientX : e.clientY;
      onResize(current - startRef.current);
      startRef.current = current;
    };

    const handleMouseUp = () => {
      document.removeEventListener("mousemove", handleMouseMove);
      document.removeEventListener("mouseup", handleMouseUp);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };

    document.addEventListener("mousemove", handleMouseMove);
    document.addEventListener("mouseup", handleMouseUp);
    document.body.style.cursor = direction === "horizontal" ? "col-resize" : "row-resize";
    document.body.style.userSelect = "none";
  }, [direction, onResize]);

  return (
    <div
      onMouseDown={handleMouseDown}
      onKeyDown={(e) => {
        const negative = direction === "horizontal" ? e.key === "ArrowLeft" : e.key === "ArrowUp";
        const positive = direction === "horizontal" ? e.key === "ArrowRight" : e.key === "ArrowDown";
        if (!negative && !positive) return;
        e.preventDefault();
        onResize(negative ? -12 : 12);
      }}
      role="separator"
      aria-label={direction === "horizontal" ? t("app.resizeHorizontal") : t("app.resizeVertical")}
      aria-orientation={direction === "horizontal" ? "vertical" : "horizontal"}
      tabIndex={0}
      className={`shrink-0 bg-border transition-colors hover:bg-primary focus-visible:bg-primary ${
        direction === "horizontal" ? "w-1 cursor-col-resize" : "h-1 cursor-row-resize"
      }`}
    />
  );
}

function AppContent() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>("explorer");
  const [activeBottomPanel, setActiveBottomPanel] = useState<BottomPanelTab | null>(null);
  const [changeViewFiles, setChangeViewFiles] = useState<string[]>([]);
  const [tabs, setTabs] = useState<EditorTab[]>([]);
  const [activeTabPath, setActiveTabPath] = useState<string | null>(null);
  const [revealPosition, setRevealPosition] = useState<{ path: string; line: number; column: number } | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteMode, setPaletteMode] = useState<"file" | "command">("file");
  const [pendingClosePath, setPendingClosePath] = useState<string | null>(null);
  const [savingBeforeClose, setSavingBeforeClose] = useState(false);

  // 可拖拽调整的面板尺寸
  const [sidebarWidth, setSidebarWidth] = useState(240);
  const [chatWidth, setChatWidth] = useState(384);
  const [bottomPanelHeight, setBottomPanelHeight] = useState(288);
  // BrowserPanel → ChatPanel 的消息传递走 ref，避免 setTimeout 时序假设
  const chatSendRef = useRef<((msg: string) => void) | null>(null);
  // CodeEditor 实例句柄：保存命令从这里取 Monaco model 的实时内容。
  const codeEditorRef = useRef<CodeEditorHandle | null>(null);

  // ── 自更新状态 ──
  // updateInfo: 后台自动检查的发现结果；null=未检查/不支持平台，{available:false}=已是最新
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  // downloadProgress: 用户点击"立即更新"后显示的下载进度
  const [downloadProgress, setDownloadProgress] = useState<UpdateProgress | null>(null);
  const [updateDismissed, setUpdateDismissed] = useState(false);

  // tabs 镜像：让依赖 tabs 的回调保持稳定引用（不在依赖里写 tabs）
  const tabsRef = useRef<EditorTab[]>([]);
  useEffect(() => { tabsRef.current = tabs; }, [tabs]);
  // activeTabPath 镜像：键盘快捷键、close 时读取最新值
  const activeTabPathRef = useRef<string | null>(null);
  useEffect(() => { activeTabPathRef.current = activeTabPath; }, [activeTabPath]);

  const handlePanelClick = useCallback((panel: SidebarPanel) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  }, []);

  const handleBottomPanelClick = useCallback((tab: BottomPanelTab) => {
    setActiveBottomPanel((prev) => (prev === tab ? null : tab));
  }, []);

  const handleFileOpen = useCallback(async (path: string, name: string, content: string) => {
    setTabs((prev) => {
      if (prev.find((t) => t.path === path)) return prev;
      return [...prev, { path, name, content, dirty: false, language: getLanguage(path) }];
    });
    setActiveTabPath(path);
  }, []);

  // 注意：依赖里不写 tabs —— 通过 tabsRef 读取最新值，避免每次按键让此回调重建。
  const handleFileSelect = useCallback(async (path: string) => {
    const existing = tabsRef.current.find((t) => t.path === path);
    if (existing) {
      setActiveTabPath(path);
      return;
    }
    try {
      const content = await tauriReadFile(path);
      const name = pathBasename(path);
      await handleFileOpen(path, name, content);
    } catch (e) {
      // 文件读失败给用户反馈，避免"点了没反应"
      toast(t("app.openFileFailed", { error: formatError(e) }), "error");
    }
  }, [handleFileOpen, toast, t]);

  const handleSearchFileOpen = useCallback(async (path: string, line: number, column: number) => {
    await handleFileSelect(path);
    setRevealPosition({ path, line, column });
  }, [handleFileSelect]);

  const closeTabImmediately = useCallback((path: string) => {
    // 关闭的是当前活动 tab：先基于 tabsRef 算出下一个 active，再 setTabs。
    // 不在 setTabs 回调里调 setActiveTabPath（setState 回调里调别的 setState 是反模式）。
    if (activeTabPathRef.current === path) {
      const remaining = tabsRef.current.filter((t) => t.path !== path);
      const last = remaining[remaining.length - 1];
      setActiveTabPath(last ? last.path : null);
    }
    setTabs((prev) => prev.filter((t) => t.path !== path));
  }, []);

  const handleTabClose = useCallback((path: string) => {
    const tab = tabsRef.current.find((item) => item.path === path);
    if (tab?.dirty) {
      setPendingClosePath(path);
      return;
    }
    closeTabImmediately(path);
  }, [closeTabImmediately]);

  const handleUnsavedResult = useCallback(async (result: UnsavedChangesResult) => {
    const path = pendingClosePath;
    if (!path || savingBeforeClose) return;
    if (result === "cancel") {
      setPendingClosePath(null);
      return;
    }
    if (result === "discard") {
      setPendingClosePath(null);
      closeTabImmediately(path);
      return;
    }

    const tab = tabsRef.current.find((item) => item.path === path);
    if (!tab) {
      setPendingClosePath(null);
      return;
    }
    setSavingBeforeClose(true);
    try {
      const content = codeEditorRef.current?.getContent(path) ?? tab.content;
      await tauriWriteFile(path, content);
      setPendingClosePath(null);
      closeTabImmediately(path);
      toast(t("app.fileSaved"), "success");
    } catch (error) {
      toast(formatError(error, t(SAVE_ERR_MSG_KEY)), "error");
    } finally {
      setSavingBeforeClose(false);
    }
  }, [closeTabImmediately, pendingClosePath, savingBeforeClose, t, toast]);

  // 内容变化只标 dirty：编辑中的内容以 Monaco model 为准（见 CodeEditor），
  // 不再每次按键把整个文件字符串拷进 React state 触发全 App 重渲染。
  const handleDirty = useCallback((path: string) => {
    setTabs((prev) =>
      prev.map((t) => (t.path === path && !t.dirty ? { ...t, dirty: true } : t))
    );
  }, []);

  const handleSave = useCallback((path: string) => {
    setTabs((prev) => prev.map((tab) => (tab.path === path ? { ...tab, dirty: false } : tab)));
  }, []);

  const handleSaveError = useCallback(() => {
    toast(t(SAVE_ERR_MSG_KEY), "error");
  }, [toast, t]);

  const handleCommand = useCallback(async (command: AppCommand) => {
    if (command === "save") {
      const tab = tabsRef.current.find((item) => item.path === activeTabPathRef.current);
      if (!tab) return;
      try {
        // 实时内容在 Monaco model 里；编辑器未挂载（不应发生）时回退 tab 快照。
        const content = codeEditorRef.current?.getContent(tab.path) ?? tab.content;
        await tauriWriteFile(tab.path, content);
        setTabs((prev) => prev.map((item) => (item.path === tab.path ? { ...item, dirty: false } : item)));
        toast(t("app.fileSaved"), "success");
      } catch (e) {
        // 编辑器自身会继续保留 dirty 状态，避免保存失败后误报已保存。
        toast(formatError(e, t(SAVE_ERR_MSG_KEY)), "error");
      }
      return;
    }
    if (command === "search" || command === "git") {
      setActiveSidebar(command);
      return;
    }
    if (command === "terminal") {
      setActiveBottomPanel("terminal");
    }
  }, [toast, t]);

  // 键盘快捷键
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey) {
        if (e.key === "p" && !e.shiftKey) {
          e.preventDefault();
          setPaletteMode("file");
          setPaletteOpen(true);
        } else if (e.key === "P" && e.shiftKey) {
          e.preventDefault();
          setPaletteMode("command");
          setPaletteOpen(true);
        } else if (e.key === "b") {
          e.preventDefault();
          setActiveSidebar((prev) => (prev ? null : "explorer"));
        } else if (e.key === "j") {
          e.preventDefault();
          setActiveBottomPanel((prev) => (prev ? null : "terminal"));
        } else if (e.key.toLowerCase() === "w") {
          e.preventDefault();
          if (activeTabPathRef.current) handleTabClose(activeTabPathRef.current);
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [handleTabClose]);

  // 启动后延迟自动检查更新（避免阻塞首屏渲染；受 6 小时节流保护）
  useEffect(() => {
    let cancelled = false;
    const tick = async () => {
      try {
        const lastRaw = localStorage.getItem(UPDATE_CHECK_STORAGE_KEY);
        const last = Number(lastRaw ?? 0);
        if (Number.isFinite(last) && last > 0 && Date.now() - last < UPDATE_CHECK_INTERVAL_MS) return;
        localStorage.setItem(UPDATE_CHECK_STORAGE_KEY, String(Date.now()));
      } catch {
        // localStorage 不可用（隐私模式）— 仍然检查，但不写入
      }
      const info = await checkForUpdate();
      if (!cancelled && info && info.available) {
        setUpdateInfo(info);
      }
    };
    const t = window.setTimeout(tick, UPDATE_CHECK_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(t);
    };
  }, []);

  // 用户点击"立即更新"
  const handleApplyUpdate = useCallback(async () => {
    setDownloadProgress({ downloaded: 0, contentLength: 0, ratio: 0 });
    const newVersion = await downloadAndInstallUpdate((p) => {
      setDownloadProgress(p);
    });
    // downloadAndInstallUpdate 成功时会自动 relaunch；下面这行仅在异常分支执行
    setDownloadProgress(null);
    if (newVersion) {
      setUpdateInfo(null);
      setUpdateDismissed(true);
    }
  }, []);

  // 稳定的 resize 回调（依赖稳定，子组件可 memo）
  const handleResizeSidebar = useCallback((d: number) => {
    setSidebarWidth((w) => Math.min(Math.max(w + d, 180), 480));
  }, []);
  const handleResizeChat = useCallback((d: number) => {
    setChatWidth((w) => Math.min(Math.max(w - d, 280), 700));
  }, []);
  const handleResizeBottom = useCallback((d: number) => {
    setBottomPanelHeight((h) => Math.min(Math.max(h - d, 100), 600));
  }, []);

  // BrowserPanel → ChatPanel 消息发送（走 ref，去掉 setTimeout/pendingMessage 双套方案）
  const handleSendToChat = useCallback((msg: string) => {
    chatSendRef.current?.(msg);
  }, []);
  const handleSendReady = useCallback((sendFn: (msg: string) => void) => {
    chatSendRef.current = sendFn;
  }, []);
  const handleOpenChangeView = useCallback((view: ChangeView, files: string[]) => {
    setChangeViewFiles(files);
    if (view === "git") {
      setActiveSidebar("git");
      return;
    }
    setActiveBottomPanel(view);
  }, []);

  return (
    <ErrorBoundary name="App">
      <div className="flex flex-col h-full">
        <TitleBar mode={mode} onModeChange={setMode} model="DeepSeek" />

        <div className="flex flex-1 min-h-0">
          <ActivityBar activePanel={activeSidebar} onPanelClick={handlePanelClick} />

          {activeSidebar && (
            <>
              <aside
                className="bg-surface border-r border-border shrink-0 overflow-y-auto animate-slideInLeft"
                style={{ width: sidebarWidth }}
              >
                <div className="flex items-center justify-between px-3 h-9 border-b border-border shrink-0">
                  <span className="text-xs font-semibold uppercase tracking-wide text-muted">
                    {t(SIDEBAR_TITLE_KEYS[activeSidebar])}
                  </span>
                  <button
                    onClick={() => setActiveSidebar(null)}
                    className="w-6 h-6 flex items-center justify-center rounded text-muted hover:text-content hover:bg-surface-3 transition-colors"
                    title={t("app.closeSidebar")}
                  >
                    ✕
                  </button>
                </div>
                <ErrorBoundary key={activeSidebar} name={`Sidebar:${activeSidebar}`}>
                  <Suspense fallback={<LoadingSkeleton />}>
                    {(() => {
                      switch (activeSidebar) {
                        case "explorer": return <FileExplorer onFileOpen={handleFileOpen} />;
                        case "search": return <SearchPanel onFileOpen={handleSearchFileOpen} />;
                        case "git": return <GitPanel />;
                        case "skills": return <SkillsPanel />;
                        case "rules": return <RulesPanel />;
                        case "memories": return <MemoriesPanel />;
                        case "mcp": return <McpPanel />;
                        case "spec": return <SpecPanel />;
                        case "remote": return <RemotePanel />;
                        case "dtcloud": return <DTCloudPanel />;
                        case "settings": return <SettingsPanel />;
                        default: return null;
                      }
                    })()}
                  </Suspense>
                </ErrorBoundary>
              </aside>
              <ResizeHandle direction="horizontal" onResize={handleResizeSidebar} />
            </>
          )}

          <main className="flex flex-1 min-w-0 flex-col">
            <ErrorBoundary name="CodeEditor">
              {tabs.length === 0 ? (
                <EditorEmptyState />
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
                    onRevealHandled={() => setRevealPosition(null)}
                  />
                </Suspense>
              )}
            </ErrorBoundary>

            {/* 底部面板 */}
            {activeBottomPanel && (
              <>
                <ResizeHandle direction="vertical" onResize={handleResizeBottom} />
                <div className="shrink-0 border-t border-border" style={{ height: bottomPanelHeight }}>
                  <div className="flex items-center bg-surface-2 border-b border-border h-9 shrink-0">
                    {BOTTOM_PANEL_TABS.map((tab) => (
                      <button
                        key={tab.id}
                        onClick={() => handleBottomPanelClick(tab.id)}
                        className={`px-3 h-full text-xs font-medium ${
                          activeBottomPanel === tab.id
                            ? "text-content border-b-2"
                            : "text-muted hover:text-content"
                        }`}
                        style={activeBottomPanel === tab.id ? { borderColor: "var(--color-primary)" } : undefined}
                      >
                        {t(tab.labelKey)}
                      </button>
                    ))}
                  </div>
                  <div className="h-[calc(100%-2.25rem)]">
                    <ErrorBoundary key={activeBottomPanel} name={`BottomPanel:${activeBottomPanel}`}>
                      <Suspense fallback={<LoadingSkeleton />}>
                        {(() => {
                          switch (activeBottomPanel) {
                            case "terminal": return <TerminalPanel />;
                            case "diff": return <DiffPanel preferredPaths={changeViewFiles} />;
                            case "review": return <ReviewPanel paths={changeViewFiles} />;
                            case "solo": return <SoloPanel />;
                            case "tasks": return <TasksPanel />;
                            case "agent": return <AgentPanel />;
                            case "browser": return <BrowserPanel onSendToChat={handleSendToChat} />;
                            case "figma": return <FigmaPanel />;
                            default: return null;
                          }
                        })()}
                      </Suspense>
                    </ErrorBoundary>
                  </div>
                </div>
              </>
            )}
          </main>

          {/* 编辑器与聊天面板之间的拖拽手柄 */}
          <ResizeHandle direction="horizontal" onResize={handleResizeChat} />

          {/* AI 聊天面板 */}
          <aside
            className="bg-surface border-l border-border shrink-0 min-w-0"
            style={{ width: chatWidth }}
          >
            <ErrorBoundary name="ChatPanel">
              <ChatPanel
                onSendReady={handleSendReady}
                onOpenChangeView={handleOpenChangeView}
                mode={mode}
                onModeChange={setMode}
              />
            </ErrorBoundary>
          </aside>
        </div>

        <StatusBar mode={mode} />

        {/* 自更新提示横幅：发现新版本时显示在底部状态栏上方 */}
        {updateInfo?.available && !updateDismissed && (
          <div
            className="fixed bottom-8 left-1/2 -translate-x-1/2 z-50 flex items-center gap-3 px-4 py-2 rounded-lg shadow-lg border"
            style={{
              background: "var(--color-surface-2)",
              borderColor: "var(--color-primary)",
              minWidth: 360,
            }}
          >
            <span className="text-sm">
              {t("app.updateFound", { version: updateInfo.version })}
            </span>
            {downloadProgress ? (
              <div className="flex items-center gap-2 min-w-[140px]">
                <div className="flex-1 h-1.5 bg-surface-3 rounded overflow-hidden">
                  <div
                    className="h-full bg-primary transition-all"
                    style={{ width: `${Math.round(downloadProgress.ratio * 100)}%` }}
                  />
                </div>
                <span className="text-xs text-muted">
                  {Math.round(downloadProgress.ratio * 100)}%
                </span>
              </div>
            ) : (
              <button
                onClick={handleApplyUpdate}
                className="px-3 py-1 text-xs rounded bg-primary text-white hover:opacity-90"
              >
                {t("app.updateNow")}
              </button>
            )}
            <button
              onClick={() => setUpdateDismissed(true)}
              className="text-muted hover:text-content text-xs"
              title={t("app.updateLater")}
            >
              ✕
            </button>
          </div>
        )}

        <CommandPalette
          open={paletteOpen}
          mode={paletteMode}
          onClose={() => setPaletteOpen(false)}
          onFileSelect={handleFileSelect}
          onCommand={handleCommand}
        />
        {pendingClosePath && (
          <UnsavedChangesDialog
            fileName={tabsRef.current.find((tab) => tab.path === pendingClosePath)?.name ?? pendingClosePath}
            saving={savingBeforeClose}
            onResult={handleUnsavedResult}
          />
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
