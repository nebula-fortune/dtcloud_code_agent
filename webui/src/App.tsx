import { useState, useEffect, useCallback, Suspense, lazy } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { useTheme } from "./hooks/useTheme";
import { useSession } from "./hooks/useSession";
import { fetchMode, setMode as persistMode } from "./lib/api";
import { SessionList } from "./components/chat/SessionList";
import { CommandPalette } from "./components/layout/CommandPalette";
import { SidebarPanel } from "./components/panels/SidebarPanel";
import type { SidebarPanel as SidebarPanelType, AppMode } from "./types";

const ChatPanel = lazy(() =>
  import("./components/chat/ChatPanel").then((m) => ({ default: m.ChatPanel }))
);

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [modeBusy, setModeBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanelType | null>(() =>
    window.matchMedia("(max-width: 768px)").matches ? null : "explorer"
  );
  const [sessionRefreshKey, setSessionRefreshKey] = useState(0);
  const [showCommandPalette, setShowCommandPalette] = useState(false);
  const [draftRequest, setDraftRequest] = useState<{ id: number; text: string } | null>(null);
  const { theme, toggleTheme } = useTheme();
  const { sessionId, startNew, setSession, error: sessionError, connectionState, retryNow } = useSession();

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

  const handlePanelClick = (panel: SidebarPanelType) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  };

  const insertFileContext = (path: string) => {
    setDraftRequest({ id: Date.now(), text: `请查看文件 @${path} ` });
    if (window.matchMedia("(max-width: 768px)").matches) setActiveSidebar(null);
  };

  const selectSession = (id: string) => {
    setSession(id);
    if (window.matchMedia("(max-width: 768px)").matches) setActiveSidebar(null);
  };

  const handleNewSession = useCallback(async () => {
    if (await startNew()) setSessionRefreshKey((k) => k + 1);
  }, [startNew]);

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key === "b") {
        e.preventDefault();
        setActiveSidebar((prev) => (prev ? null : "explorer"));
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
        setShowCommandPalette(false);
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [handleNewSession]);

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full bg-base">
        <TitleBar
          mode={mode}
          onModeChange={handleModeChange}
          modeBusy={modeBusy}
          theme={theme}
          onThemeToggle={toggleTheme}
        />

        <div className="flex flex-1 min-h-0">
          <ActivityBar
            activePanel={activeSidebar}
            onPanelClick={handlePanelClick}
            onChatClick={() => setActiveSidebar(null)}
          />

          {activeSidebar && (
            <>
            <button className="mobile-sidebar-backdrop" onClick={() => setActiveSidebar(null)} aria-label="关闭侧边栏" />
            <aside className="web-sidebar w-60 bg-surface border-r border-border-1 shrink-0 flex flex-col overflow-hidden panel-enter" aria-label="侧边栏">
              <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border-1 shrink-0">
                <span className="text-xs font-semibold uppercase tracking-wide text-content-3">
                  {activeSidebar === "explorer" ? "文件" :
                   activeSidebar === "sessions" ? "会话" :
                   activeSidebar === "skills" ? "技能" :
                   activeSidebar === "search" ? "搜索" :
                   activeSidebar === "git" ? "源代码管理" :
                   activeSidebar === "rules" ? "规则" :
                   activeSidebar === "memories" ? "记忆" :
                   activeSidebar === "mcp" ? "插件" :
                   activeSidebar === "tools" ? "工具" : "设置"}
                </span>
                <button
                  onClick={() => setActiveSidebar(null)}
                  className="text-muted hover:text-content transition-colors text-xs"
                  aria-label="关闭侧边栏"
                >
                  ✕
                </button>
              </div>
              <div className="flex-1 overflow-y-auto">
                {activeSidebar === "sessions" ? (
                  <SessionList
                    currentSessionId={sessionId ?? ""}
                    onSelect={selectSession}
                    onNewSession={handleNewSession}
                    refreshKey={sessionRefreshKey}
                  />
                ) : (
                  <SidebarPanel
                    panel={activeSidebar}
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
          activeSidebar={activeSidebar}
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
            onToggleSidebar={() => setActiveSidebar((p) => (p ? null : "explorer"))}
            onClearChat={() => setNotice("清空会话请使用“新建会话”，避免误删服务端历史")}
          />
        )}
      </div>
    </ErrorBoundary>
  );
}
