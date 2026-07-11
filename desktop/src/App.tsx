import { useState, useEffect, useCallback, lazy, Suspense } from "react";
import { ErrorBoundary } from "./components/common/ErrorBoundary";
import { ToastProvider } from "./components/common/Toast";
import { LoadingSkeleton } from "./components/common/LoadingSkeleton";
import { TitleBar } from "./components/layout/TitleBar";
import { ActivityBar } from "./components/layout/ActivityBar";
import { StatusBar } from "./components/layout/StatusBar";
import { CodeEditor } from "./components/editor/CodeEditor";
import { ChatPanel } from "./components/chat/ChatPanel";
import { FileExplorer } from "./components/panels/FileExplorer";
import { CommandPalette } from "./components/panels/CommandPalette";

// 非默认面板：懒加载，减少首屏包体积（FileExplorer / CodeEditor / ChatPanel 为默认视图，保持同步加载）
const SearchPanel = lazy(() => import("./components/panels/SearchPanel").then(m => ({ default: m.SearchPanel })));
const GitPanel = lazy(() => import("./components/panels/GitPanel").then(m => ({ default: m.GitPanel })));
const SkillsPanel = lazy(() => import("./components/panels/SkillsPanel").then(m => ({ default: m.SkillsPanel })));
const RulesPanel = lazy(() => import("./components/panels/RulesPanel").then(m => ({ default: m.RulesPanel })));
const MemoriesPanel = lazy(() => import("./components/panels/MemoriesPanel").then(m => ({ default: m.MemoriesPanel })));
const McpPanel = lazy(() => import("./components/panels/McpPanel").then(m => ({ default: m.McpPanel })));
const ToolsPanel = lazy(() => import("./components/panels/ToolsPanel").then(m => ({ default: m.ToolsPanel })));
const SettingsPanel = lazy(() => import("./components/panels/SettingsPanel").then(m => ({ default: m.SettingsPanel })));
const TerminalPanel = lazy(() => import("./components/panels/TerminalPanel").then(m => ({ default: m.TerminalPanel })));
const DiffPanel = lazy(() => import("./components/panels/DiffPanel").then(m => ({ default: m.DiffPanel })));
const ReviewPanel = lazy(() => import("./components/panels/ReviewPanel").then(m => ({ default: m.ReviewPanel })));
const SoloPanel = lazy(() => import("./components/panels/SoloPanel").then(m => ({ default: m.SoloPanel })));
const TasksPanel = lazy(() => import("./components/panels/TasksPanel").then(m => ({ default: m.TasksPanel })));
const AgentPanel = lazy(() => import("./components/panels/AgentPanel").then(m => ({ default: m.AgentPanel })));
const BrowserPanel = lazy(() => import("./components/panels/BrowserPanel").then(m => ({ default: m.BrowserPanel })));
const FigmaPanel = lazy(() => import("./components/panels/FigmaPanel").then(m => ({ default: m.FigmaPanel })));

import { tauriReadFile } from "./lib/tauri";
import { getLanguage } from "./lib/utils";
import type { SidebarPanel, BottomPanelTab, AppMode, EditorTab } from "./types";

export function App() {
  const [mode, setMode] = useState<AppMode>("build");
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>("explorer");
  const [activeBottomPanel, setActiveBottomPanel] = useState<BottomPanelTab | null>(null);
  const [tabs, setTabs] = useState<EditorTab[]>([]);
  const [activeTabPath, setActiveTabPath] = useState<string | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteMode, setPaletteMode] = useState<"file" | "command">("file");

  const handlePanelClick = (panel: SidebarPanel) => {
    setActiveSidebar((prev) => (prev === panel ? null : panel));
  };

  const handleBottomPanelClick = (tab: BottomPanelTab) => {
    setActiveBottomPanel((prev) => (prev === tab ? null : tab));
  };

  const handleFileOpen = useCallback(async (path: string, name: string, content: string) => {
    setTabs((prev) => {
      if (prev.find((t) => t.path === path)) return prev;
      return [...prev, { path, name, content, dirty: false, language: getLanguage(path) }];
    });
    setActiveTabPath(path);
  }, []);

  const handleFileSelect = useCallback(async (path: string) => {
    const existing = tabs.find((t) => t.path === path);
    if (existing) {
      setActiveTabPath(path);
      return;
    }
    try {
      const content = await tauriReadFile(path);
      const name = path.split("/").pop() || path;
      handleFileOpen(path, name, content);
    } catch {}
  }, [tabs, handleFileOpen]);

  const handleTabClose = useCallback((path: string) => {
    setTabs((prev) => {
      const filtered = prev.filter((t) => t.path !== path);
      if (activeTabPath === path) {
        setActiveTabPath(filtered.length > 0 ? filtered[filtered.length - 1].path : null);
      }
      return filtered;
    });
  }, [activeTabPath]);

  const handleContentChange = useCallback((path: string, content: string) => {
    setTabs((prev) =>
      prev.map((t) => {
        if (t.path === path) {
          return { ...t, content, dirty: true };
        }
        return t;
      })
    );
  }, []);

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
        }
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, []);

  const sidebarContent = () => {
    switch (activeSidebar) {
      case "explorer": return <FileExplorer onFileOpen={handleFileOpen} />;
      case "search": return <SearchPanel />;
      case "git": return <GitPanel />;
      case "skills": return <SkillsPanel />;
      case "rules": return <RulesPanel />;
      case "memories": return <MemoriesPanel />;
      case "mcp": return <McpPanel />;
      case "tools": return <ToolsPanel />;
      case "settings": return <SettingsPanel />;
      default: return null;
    }
  };

  const bottomPanelContent = () => {
    switch (activeBottomPanel) {
      case "terminal": return <TerminalPanel />;
      case "diff": return <DiffPanel />;
      case "review": return <ReviewPanel />;
      case "solo": return <SoloPanel />;
      case "tasks": return <TasksPanel />;
      case "agent": return <AgentPanel />;
      case "browser": return <BrowserPanel />;
      case "figma": return <FigmaPanel />;
      default: return null;
    }
  };

  return (
    <ErrorBoundary>
      <ToastProvider>
        <div className="flex flex-col h-full">
        <TitleBar mode={mode} onModeChange={setMode} model="DeepSeek" />

        <div className="flex flex-1 min-h-0">
          <ActivityBar activePanel={activeSidebar} onPanelClick={handlePanelClick} />

          {activeSidebar && (
            <aside className="w-60 bg-surface border-r border-border shrink-0 overflow-y-auto">
              <Suspense fallback={<LoadingSkeleton />}>
                {sidebarContent()}
              </Suspense>
            </aside>
          )}

          <main className="flex flex-1 min-w-0 flex-col">
            <CodeEditor
              tabs={tabs}
              activeTabPath={activeTabPath}
              onTabSwitch={setActiveTabPath}
              onTabClose={handleTabClose}
              onContentChange={handleContentChange}
            />

            {/* 底部面板 */}
            {activeBottomPanel && (
              <>
                <div className="h-1 bg-border cursor-row-resize shrink-0" />
                <div className="h-72 shrink-0 border-t border-border">
                  <div className="flex items-center bg-surface-2 border-b border-border h-9 shrink-0">
                    {(["terminal", "diff", "review", "solo", "tasks", "agent", "browser", "figma"] as BottomPanelTab[]).map((tab) => (
                      <button
                        key={tab}
                        onClick={() => handleBottomPanelClick(tab)}
                        className={`px-3 h-full text-xs font-medium ${
                          activeBottomPanel === tab
                            ? "text-content border-b-2"
                            : "text-muted hover:text-content"
                        }`}
                        style={activeBottomPanel === tab ? { borderColor: "var(--color-primary)" } : undefined}
                      >
                        {tab}
                      </button>
                    ))}
                  </div>
                  <div className="h-[calc(100%-2.25rem)]">
                    <Suspense fallback={<LoadingSkeleton />}>
                      {bottomPanelContent()}
                    </Suspense>
                  </div>
                </div>
              </>
            )}
          </main>

          {/* AI 聊天面板 */}
          <aside className="w-96 bg-surface border-l border-border shrink-0 min-w-0">
            <ChatPanel />
          </aside>
        </div>

        <StatusBar mode={mode} />

        <CommandPalette
          open={paletteOpen}
          mode={paletteMode}
          onClose={() => setPaletteOpen(false)}
          onFileSelect={handleFileSelect}
        />
      </div>
      </ToastProvider>
    </ErrorBoundary>
  );
}
