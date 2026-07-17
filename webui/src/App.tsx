import { useState, useEffect } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { ChatPanel } from "./components/chat/ChatPanel";
import { useTheme } from "./hooks/useTheme";
import { useSession } from "./hooks/useSession";
import type { SidebarPanel, AppMode } from "./types";

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>("explorer");
  const { theme, toggleTheme } = useTheme();
  const { sessionId, startNew } = useSession();

  const handlePanelClick = (panel: SidebarPanel) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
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
          {activeSidebar && (
            <aside className="w-60 bg-surface border-r border-border shrink-0 overflow-y-auto">
              <SidebarContent panel={activeSidebar} />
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

          {/* AI Chat Panel */}
          <aside className="w-96 bg-surface border-l border-border shrink-0 min-w-0">
            <ChatPanel key={sessionId ?? "loading"} sessionId={sessionId ?? ""} onNewSession={startNew} />
          </aside>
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
