import { lazy, Suspense } from "react";
import { useTranslation } from "react-i18next";
import { LoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import type { SidebarPanel as SP } from "../../types";

// 全部面板懒加载：文件树/技能/MCP/工具实现与 sidebarApi 随之移出 entry chunk
// （侧栏打开时才需要；首屏宽屏的 explorer 面板走 LazyPanel 骨架屏过渡）。
const FileExplorerPanel = lazy(() => import("./FileExplorerPanel").then((module) => ({ default: module.FileExplorerPanel })));
const SkillsPanel = lazy(() => import("./SkillsPanel").then((module) => ({ default: module.SkillsPanel })));
const McpPanel = lazy(() => import("./McpPanel").then((module) => ({ default: module.McpPanel })));
const ToolsPanel = lazy(() => import("./ToolsPanel").then((module) => ({ default: module.ToolsPanel })));
const EmptyPanel = lazy(() => import("./EmptyPanel").then((module) => ({ default: module.EmptyPanel })));
const SearchPanel = lazy(() => import("./SearchPanel").then((module) => ({ default: module.SearchPanel })));
const SettingsPanel = lazy(() => import("./SettingsPanel").then((module) => ({ default: module.SettingsPanel })));
const GitPanel = lazy(() => import("./GitPanel").then((module) => ({ default: module.GitPanel })));

function LazyPanel({ children }: { children: React.ReactNode }) {
  const { t } = useTranslation();
  return (
    <Suspense fallback={<LoadingSkeleton className="p-3 text-xs" message={t("sidebarPanel.loading")} />}>
      {children}
    </Suspense>
  );
}

interface Props {
  panel: SP;
  onInsertContext?: (path: string) => void;
}

function RulesPanel() {
  const { t } = useTranslation();
  return <EmptyPanel icon="rules" title={t("sidebarPanel.rulesTitle")} description={t("sidebarPanel.rulesEmpty")} />;
}

function MemoriesPanel() {
  const { t } = useTranslation();
  return <EmptyPanel icon="memories" title={t("panel.memories")} description={t("sidebarPanel.memoriesEmpty")} />;
}

/** 侧栏面板 dispatcher：按 panel id 渲染对应面板组件（每面板一个文件，全部懒加载）。 */
export function SidebarPanel({ panel, onInsertContext }: Props) {
  switch (panel) {
    case "explorer":
      return <LazyPanel><FileExplorerPanel onInsertContext={onInsertContext} /></LazyPanel>;
    case "search":
      return <LazyPanel><SearchPanel onInsertContext={onInsertContext} /></LazyPanel>;
    case "git":
      return <LazyPanel><GitPanel /></LazyPanel>;
    case "skills":
      return <LazyPanel><SkillsPanel /></LazyPanel>;
    case "rules":
      return <LazyPanel><RulesPanel /></LazyPanel>;
    case "memories":
      return <LazyPanel><MemoriesPanel /></LazyPanel>;
    case "mcp":
      return <LazyPanel><McpPanel /></LazyPanel>;
    case "tools":
      return <LazyPanel><ToolsPanel /></LazyPanel>;
    case "settings":
      return <LazyPanel><SettingsPanel /></LazyPanel>;
    default:
      return <div className="p-3 text-xs text-content-4">Panel: {panel}</div>;
  }
}
