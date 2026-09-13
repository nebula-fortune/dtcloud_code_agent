import { lazy, Suspense } from "react";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import type { KeepAliveTab } from "../../hooks/useBottomPanelKeepAlive";
import type { BottomPanelTab } from "../../types";

// chrome（手柄/tab 栏）由 App 在打开时渲染；这里只负责内容区——
// 终端/审查是 keep-alive 面板，卸载会杀 PTY / 丢流式结果，
// 关闭面板只是高度归零 + display:none，不卸载组件。
const TerminalPanel = lazy(() => import("../panels/TerminalPanel").then(m => ({ default: m.TerminalPanel })));
const DiffPanel = lazy(() => import("../panels/DiffPanel").then(m => ({ default: m.DiffPanel })));
const ReviewPanel = lazy(() => import("../panels/ReviewPanel").then(m => ({ default: m.ReviewPanel })));
const SoloPanel = lazy(() => import("../panels/SoloPanel").then(m => ({ default: m.SoloPanel })));
const TasksPanel = lazy(() => import("../panels/TasksPanel").then(m => ({ default: m.TasksPanel })));
const AgentPanel = lazy(() => import("../panels/AgentPanel").then(m => ({ default: m.AgentPanel })));
const BrowserPanel = lazy(() => import("../panels/BrowserPanel").then(m => ({ default: m.BrowserPanel })));
const FigmaPanel = lazy(() => import("../panels/FigmaPanel").then(m => ({ default: m.FigmaPanel })));

interface BottomPanelHostProps {
  activeTab: BottomPanelTab | null;
  /** keep-alive 面板（terminal/review）首次激活过的集合，只增不减。 */
  keepAliveVisited: ReadonlySet<KeepAliveTab>;
  changeViewFiles: string[];
  onSendToChat: (message: string) => void;
}

/** 底部面板内容宿主：keep-alive 常驻 + 其余面板随 tab 挂载/卸载。 */
export function BottomPanelHost({ activeTab, keepAliveVisited, changeViewFiles, onSendToChat }: BottomPanelHostProps) {
  return (
    <>
      {/* keep-alive 容器：terminal/review 首次激活后常驻，hidden 切换可见性 */}
      {keepAliveVisited.has("terminal") && (
        <div className="h-full" hidden={activeTab !== "terminal"}>
          <ErrorBoundary key="terminal" name="BottomPanel:terminal">
            <Suspense fallback={null}><TerminalPanel /></Suspense>
          </ErrorBoundary>
        </div>
      )}
      {keepAliveVisited.has("review") && (
        <div className="h-full" hidden={activeTab !== "review"}>
          <ErrorBoundary key="review" name="BottomPanel:review">
            <Suspense fallback={null}><ReviewPanel paths={changeViewFiles} /></Suspense>
          </ErrorBoundary>
        </div>
      )}
      {/* 其余面板维持挂载/卸载（无跨 tab 状态） */}
      {(() => {
        if (!activeTab || activeTab === "terminal" || activeTab === "review") {
          return null; // keep-alive 容器已在上文渲染
        }
        const panel = {
          diff: <DiffPanel preferredPaths={changeViewFiles} />,
          solo: <SoloPanel />,
          tasks: <TasksPanel />,
          agent: <AgentPanel />,
          browser: <BrowserPanel onSendToChat={onSendToChat} />,
          figma: <FigmaPanel />,
        }[activeTab];
        if (!panel) return null;
        return (
          <ErrorBoundary key={activeTab} name={`BottomPanel:${activeTab}`}>
            <Suspense fallback={<LoadingSkeleton />}>{panel}</Suspense>
          </ErrorBoundary>
        );
      })()}
    </>
  );
}
