import { useState, useEffect, Suspense, lazy } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { useTheme } from "./hooks/useTheme";
import { useSession } from "./hooks/useSession";
import { SessionList } from "./components/chat/SessionList";
import type { SidebarPanel, AppMode } from "./types";

// Code splitting: the chat panel is the heaviest module (useChat hook +
// MessageBubble + streaming state machine + Markdown renderer). Lazy-load
// it so the initial paint only ships the title / activity bar / status
// bar / placeholder editor. The Suspense fallback shows a "Loading chat…"
// placeholder while the chunk is being fetched (dev) or parsed (prod).
//
// Vite's rollup auto-splits the lazy() import into a separate chunk; the
// cost shows up as one extra HTTP request on first session open, not on
// the initial bundle. The chat chunk also gets preloaded in the
// background as soon as the user lands on the page (see the link rel
// in index.html) so the first interaction doesn't pay the latency.
const ChatPanel = lazy(() => import("./components/chat/ChatPanel").then((m) => ({ default: m.ChatPanel })));

function ChatPanelFallback() {
  return (
    <aside className="w-96 bg-surface border-l border-border shrink-0 min-w-0 flex items-center justify-center text-muted text-sm">
      Loading chat…
    </aside>
  );
}

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>("explorer");
  const [sessionRefreshKey, setSessionRefreshKey] = useState(0);
  const { theme, toggleTheme } = useTheme();
  const { sessionId, startNew, setSession } = useSession();

  const handlePanelClick = (panel: SidebarPanel) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  };

  const handleNewSession = async () => {
    await startNew();
    // Bump the refresh key so the SessionList refetches immediately
    // instead of waiting for the next 10s poll.
    setSessionRefreshKey((k) => k + 1);
  };

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey) {
        if (e.key === "b") {
          e.preventDefault();
          setActiveSidebar((prev) => (prev ? null : "explorer"));
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, []);

  return (
    <ErrorBoundary>
      <div className="flex flex-col h-full">
        <TitleBar
          mode={mode}
          onModeChange={setMode}
          theme={theme}
          onThemeToggle={toggleTheme}
          model="DeepSeek"
        />

        <div className="flex flex-1 min-h-0">
          <ActivityBar activePanel={activeSidebar} onPanelClick={handlePanelClick} />

          {/* Sidebar */}
          {activeSidebar === "explorer" && (
            <aside className="w-60 bg-surface border-r border-border shrink-0 overflow-y-auto">
              <SidebarContent panel={activeSidebar} />
            </aside>
          )}
          {activeSidebar === "sessions" && sessionId && (
            <aside className="w-60 bg-surface border-r border-border shrink-0 flex flex-col">
              <SessionList
                currentSessionId={sessionId}
                onSelect={setSession}
                onNewSession={handleNewSession}
                refreshKey={sessionRefreshKey}
              />
            </aside>
          )}

          {/* Editor area placeholder */}
          <main className="flex flex-1 min-w-0 flex-col">
            <div className="flex-1 flex items-center justify-center bg-base text-muted text-sm">
              <div className="text-center space-y-2">
                <div
                  className="w-12 h-12 rounded mx-auto flex items-center justify-center text-white font-bold text-xl"
                  style={{ background: "var(--color-primary)" }}
                >
                  D
                </div>
                <div>DTCloud 编程智能体</div>
                <div className="text-xs">编辑器将在计划 2 中实现</div>
              </div>
            </div>
          </main>

          {/* AI Chat Panel (lazy-loaded chunk) */}
          <Suspense fallback={<ChatPanelFallback />}>
            <ChatPanel
              key={sessionId ?? "loading"}
              sessionId={sessionId ?? ""}
              onNewSession={startNew}
            />
          </Suspense>
        </div>

        <StatusBar mode={mode} />
      </div>
    </ErrorBoundary>
  );
}

function SidebarContent({ panel }: { panel: SidebarPanel }) {
  return (
    <div className="p-3">
      <h2 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">
        {panel}
      </h2>
      <p className="text-xs text-muted">
        此面板将在后续计划中实现。
      </p>
    </div>
  );
}
