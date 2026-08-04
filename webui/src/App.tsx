import { useState, useEffect, useCallback, Suspense, lazy, type SetStateAction } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { useTheme } from "./hooks/useTheme";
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
import { SidebarPanel } from "./components/panels/SidebarPanel";
import type { SidebarPanel as SidebarPanelType, AppMode } from "./types";

const ChatPanel = lazy(() =>
  import("./components/chat/ChatPanel").then((m) => ({ default: m.ChatPanel }))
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
  const [mode, setMode] = useState<AppMode>("build");
  const [modeBusy, setModeBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [sidebar, setSidebarRaw] = useState<SidebarState>(loadSidebarState);
  const [sessionRefreshKey, setSessionRefreshKey] = useState(0);
  const [showCommandPalette, setShowCommandPalette] = useState(false);
  const [draftRequest, setDraftRequest] = useState<{ id: number; text: string } | null>(null);
  const { theme, toggleTheme } = useTheme();
  const { sessionId, startNew, setSession, error: sessionError, connectionState, retryNow } = useSession();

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
    fetchMode(sessionId).then(setMode).catch(() => {});
  }, [sessionId]);

  const handleModeChange = async (next: AppMode) => {
    if (!sessionId || next === mode || modeBusy) return;
    setModeBusy(true);
    try {
      setMode(await persistMode(sessionId, next));
      setNotice(null);
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "模式切换失败");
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
    setDraftRequest({ id: Date.now(), text: `请查看文件 @${path} ` });
    if (window.matchMedia("(max-width: 768px)").matches) collapseSidebar();
  };

  const selectSession = (id: string) => {
    setSession(id);
    if (window.matchMedia("(max-width: 768px)").matches) collapseSidebar();
  };

  const handleNewSession = useCallback(async () => {
    if (await startNew()) setSessionRefreshKey((k) => k + 1);
  }, [startNew]);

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
      if (e.key === "Escape") {
        // Esc 优先级:先关命令面板,否则收起侧栏。
        if (showCommandPalette) {
          setShowCommandPalette(false);
        } else {
          collapseSidebar();
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [handleNewSession, cycleSidebarMode, collapseSidebar, showCommandPalette]);

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full bg-base">
        <TitleBar
          mode={mode}
          onModeChange={handleModeChange}
          modeBusy={modeBusy}
          theme={theme}
          onThemeToggle={toggleTheme}
          sidebarVisible={sidebarFull}
          onToggleSidebar={cycleSidebarMode}
        />

        <div className="flex flex-1 min-h-0">
          {sidebar.mode !== "hidden" && (
            <ActivityBar
              // 侧栏状态切换时强制重建活动栏，避免条件渲染的活动指示线被复用后残留。
              key={`${sidebar.mode}:${sidebar.panel}`}
              activePanel={sidebarFull ? sidebar.panel : null}
              onPanelClick={selectPanel}
              onChatClick={collapseSidebar}
            />
          )}

          {sidebarFull && (
            <>
            <button className="mobile-sidebar-backdrop" onClick={collapseSidebar} aria-label="关闭侧边栏" />
            <aside
              key={`${sidebar.mode}:${sidebar.panel}`}
              className="web-sidebar w-60 bg-surface border-r border-border-1 shrink-0 flex flex-col overflow-hidden"
              aria-label="侧边栏"
            >
              <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border-1 shrink-0">
                <span className="text-xs font-semibold uppercase tracking-wide text-content-3">
                  {sidebar.panel === "explorer" ? "文件" :
                   sidebar.panel === "sessions" ? "会话" :
                   sidebar.panel === "skills" ? "技能" :
                   sidebar.panel === "search" ? "搜索" :
                   sidebar.panel === "git" ? "源代码管理" :
                   sidebar.panel === "rules" ? "规则" :
                   sidebar.panel === "memories" ? "记忆" :
                   sidebar.panel === "mcp" ? "插件" :
                   sidebar.panel === "tools" ? "工具" : "设置"}
                </span>
                <button
                  onClick={collapseSidebar}
                  className="text-muted hover:text-content transition-colors text-xs"
                  aria-label="关闭侧边栏"
                >
                  ✕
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
                    sessionId={sessionId ?? ""}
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
                  {connectionState === "connecting" ? "正在连接本地服务…" : (sessionError || "本地服务暂不可用")}
                </span>
                <button type="button" onClick={retryNow} disabled={connectionState === "connecting"}>
                  <span className="hidden sm:inline">立即</span>重试
                </button>
              </div>
            )}
            <div className="flex-1 min-h-0 flex">
              <Suspense fallback={
                <div className="flex-1 flex items-center justify-center text-content-3 text-sm">正在加载对话…</div>
              }>
                <ChatPanel
                  key={sessionId ?? "loading"}
                  sessionId={sessionId ?? ""}
                  onNewSession={startNew}
                  draftRequest={draftRequest}
                  connected={connectionState === "connected" && !!sessionId}
                />
              </Suspense>
            </div>

          </main>
        </div>

        <StatusBar
          mode={mode}
          sidebarMode={sidebar.mode}
          connectionState={connectionState}
        />

        {notice && (
          <div className="fixed bottom-10 left-1/2 z-toast -translate-x-1/2 max-w-[min(92vw,560px)] rounded border border-danger/40 bg-surface px-4 py-2 text-sm text-danger shadow-lg" role="alert">
            {notice}
            <button className="ml-3 text-content-3 hover:text-content" onClick={() => setNotice(null)} aria-label="关闭提示">×</button>
          </div>
        )}

        {showCommandPalette && (
          <CommandPalette
            onClose={() => setShowCommandPalette(false)}
            onNewSession={handleNewSession}
            onToggleTheme={toggleTheme}
            onToggleSidebar={cycleSidebarMode}
            onClearChat={() => setNotice("清空会话请使用“新建会话”，避免误删服务端历史")}
          />
        )}
      </div>
    </ErrorBoundary>
  );
}
