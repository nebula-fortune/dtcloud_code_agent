import { useState, useEffect, Suspense, lazy } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { useTheme } from "./hooks/useTheme";
import { useSession } from "./hooks/useSession";
import { SessionList } from "./components/chat/SessionList";
import { CommandPalette } from "./components/layout/CommandPalette";
import { BottomPanel } from "./components/panels/BottomPanel";
import { SidebarPanel } from "./components/panels/SidebarPanel";
import type { SidebarPanel as SidebarPanelType, AppMode } from "./types";

const ChatPanel = lazy(() =>
  import("./components/chat/ChatPanel").then((m) => ({ default: m.ChatPanel }))
);

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanelType | null>("explorer");
  const [sessionRefreshKey, setSessionRefreshKey] = useState(0);
  const [showCommandPalette, setShowCommandPalette] = useState(false);
  const [showBottomPanel, setShowBottomPanel] = useState(false);
  const [bottomTab, setBottomTab] = useState("terminal");
  const { theme, toggleTheme } = useTheme();
  const { sessionId, startNew, setSession } = useSession();

  const handlePanelClick = (panel: SidebarPanelType) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  };

  const handleNewSession = async () => {
    await startNew();
    setSessionRefreshKey((k) => k + 1);
  };

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key === "b") {
        e.preventDefault();
        setActiveSidebar((prev) => (prev ? null : "explorer"));
      }
      if (mod && e.key === "j") {
        e.preventDefault();
        setShowBottomPanel((p) => !p);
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
  }, []);

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full bg-base">
        <TitleBar
          mode={mode}
          onModeChange={setMode}
          theme={theme}
          onThemeToggle={toggleTheme}
        />

        <div className="flex flex-1 min-h-0">
          <ActivityBar activePanel={activeSidebar} onPanelClick={handlePanelClick} />

          {activeSidebar && (
            <aside className="w-60 bg-surface border-r border-border-1 shrink-0 flex flex-col overflow-hidden panel-enter">
              <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border-1 shrink-0">
                <span className="text-xs font-semibold uppercase tracking-wide text-content-3">
                  {activeSidebar === "explorer" ? "Explorer" :
                   activeSidebar === "sessions" ? "Sessions" :
                   activeSidebar === "skills" ? "Skills" :
                   activeSidebar}
                </span>
                <button
                  onClick={() => setActiveSidebar(null)}
                  className="text-muted hover:text-content transition-colors text-xs"
                >
                  ✕
                </button>
              </div>
              <div className="flex-1 overflow-y-auto">
                {activeSidebar === "sessions" ? (
                  <SessionList
                    currentSessionId={sessionId ?? ""}
                    onSelect={setSession}
                    onNewSession={handleNewSession}
                    refreshKey={sessionRefreshKey}
                  />
                ) : (
                  <SidebarPanel
                    panel={activeSidebar}
                    sessionId={sessionId ?? ""}
                  />
                )}
              </div>
            </aside>
          )}

          <main className="flex flex-1 min-w-0 min-h-0 flex-col">
            <div className="flex-1 min-h-0 flex">
              <Suspense fallback={
                <div className="flex-1 flex items-center justify-center text-content-3 text-sm">Loading chat…</div>
              }>
                <ChatPanel
                  key={sessionId ?? "loading"}
                  sessionId={sessionId ?? ""}
                  onNewSession={startNew}
                  mode={mode}
                  hasSidebar={!!activeSidebar}
                />
              </Suspense>
            </div>

            {showBottomPanel && (
              <BottomPanel activeTab={bottomTab} onTabChange={setBottomTab} />
            )}
          </main>
        </div>

        <StatusBar
          mode={mode}
          activeSidebar={activeSidebar}
          showBottomPanel={showBottomPanel}
          onToggleBottomPanel={() => setShowBottomPanel((p) => !p)}
        />

        {showCommandPalette && (
          <CommandPalette
            onClose={() => setShowCommandPalette(false)}
            onNewSession={handleNewSession}
            onToggleTheme={toggleTheme}
            onToggleSidebar={() => setActiveSidebar((p) => (p ? null : "explorer"))}
            onToggleBottomPanel={() => setShowBottomPanel((p) => !p)}
          />
        )}
      </div>
    </ErrorBoundary>
  );
}
