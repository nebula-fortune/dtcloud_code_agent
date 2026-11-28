import { lazy, Suspense } from "react";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { LoadingSkeleton } from "../common/LoadingSkeleton";
import { FileExplorer } from "../panels/FileExplorer";
import { rulesTransport } from "../../lib/rulesTransport";
import { memoriesTransport } from "../../lib/memoriesTransport";
import type { SidebarPanel } from "../../types";

const SearchPanel = lazy(() => import("../panels/SearchPanel").then(m => ({ default: m.SearchPanel })));
const GitPanel = lazy(() => import("../panels/GitPanel").then(m => ({ default: m.GitPanel })));
const SkillsPanel = lazy(() => import("../panels/SkillsPanel").then(m => ({ default: m.SkillsPanel })));
const RulesPanel = lazy(() => import("@dtcloud/shared-ui/components/panels/RulesPanel").then(m => ({ default: m.RulesPanel })));
const MemoriesPanel = lazy(() => import("@dtcloud/shared-ui/components/panels/MemoriesPanel").then(m => ({ default: m.MemoriesPanel })));
const McpPanel = lazy(() => import("../panels/McpPanel").then(m => ({ default: m.McpPanel })));
const SpecPanel = lazy(() => import("../panels/SpecPanel").then(m => ({ default: m.SpecPanel })));
const RemotePanel = lazy(() => import("../panels/RemotePanel").then(m => ({ default: m.RemotePanel })));
const DTCloudPanel = lazy(() => import("../panels/DTCloudPanel").then(m => ({ default: m.DTCloudPanel })));
const DtFramePanel = lazy(() => import("../panels/DtFramePanel").then(m => ({ default: m.DtFramePanel })));
const ResourcePanel = lazy(() => import("../panels/ResourcePanel").then(m => ({ default: m.ResourcePanel })));

interface SidebarHostProps {
  panel: SidebarPanel;
  onFileOpen: (path: string, name: string, content: string) => void;
  onFileIntent: () => void;
  onProjectChange: (path: string) => void;
  onSearchFileOpen: (path: string, line: number, column: number) => void;
  /** 草稿脏状态上报（rules/memories 编辑中）：App 据此在切面板/收侧栏前确认。 */
  onDirtyChange?: (dirty: boolean) => void;
}

/** 侧栏面板宿主：按 panel id 渲染对应面板（懒加载 + 错误边界 + 统一样 loading）。 */
export function SidebarHost({ panel, onFileOpen, onFileIntent, onProjectChange, onSearchFileOpen, onDirtyChange }: SidebarHostProps) {
  return (
    <ErrorBoundary key={panel} name={`Sidebar:${panel}`}>
      <Suspense fallback={<LoadingSkeleton />}>
        {(() => {
          switch (panel) {
            case "explorer": return <FileExplorer onFileOpen={onFileOpen} onFileIntent={onFileIntent} onProjectChange={onProjectChange} />;
            case "search": return <SearchPanel onFileOpen={onSearchFileOpen} />;
            case "git": return <GitPanel />;
            case "skills": return <SkillsPanel />;
            case "rules": return <RulesPanel transport={rulesTransport} onDirtyChange={onDirtyChange} />;
            case "memories": return <MemoriesPanel transport={memoriesTransport} onDirtyChange={onDirtyChange} />;
            case "mcp": return <McpPanel />;
            case "spec": return <SpecPanel />;
            case "remote": return <RemotePanel />;
            case "dtcloud": return <DTCloudPanel />;
            case "dtframe": return <DtFramePanel />;
            case "resources": return <ResourcePanel />;
            // settings 由 App 层拦截走设置中心模态，不再进侧栏
            default: return null;
          }
        })()}
      </Suspense>
    </ErrorBoundary>
  );
}
