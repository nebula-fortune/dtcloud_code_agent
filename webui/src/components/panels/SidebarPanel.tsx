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
const SearchPanel = lazy(() => import("./SearchPanel").then((module) => ({ default: module.SearchPanel })));
const GitPanel = lazy(() => import("./GitPanel").then((module) => ({ default: module.GitPanel })));
const RulesPanel = lazy(() => import("./RulesPanel").then((module) => ({ default: module.RulesPanel })));
const MemoriesPanel = lazy(() => import("./MemoriesPanel").then((module) => ({ default: module.MemoriesPanel })));
const AutomationsPanel = lazy(() => import("./AutomationsPanel").then((module) => ({ default: module.AutomationsPanel })));
const SubagentsPanel = lazy(() => import("./SubagentsPanel").then((module) => ({ default: module.SubagentsPanel })));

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
  /** 草稿脏状态上报：仅 rules/memories 接线（有可丢草稿的面板）。 */
  onDirtyChange?: (dirty: boolean) => void;
}

/** 自带 PanelHeader 横条的面板：壳层不再画自己的标题栏（避免双横条），
 *  由 SidebarSection 把关闭钮浮动到 PanelHeader 行。新增面板若带
 *  PanelHeader，记得加进这里。 */
export const PANELS_WITH_HEADER: ReadonlySet<SP> = new Set(["explorer", "git", "rules", "memories", "automations", "subagents", "skills", "mcp", "tools"] as const);

/** 侧栏面板 dispatcher：按 panel id 渲染对应面板组件（每面板一个文件，全部懒加载）。 */
export function SidebarPanel({ panel, onInsertContext, onDirtyChange }: Props) {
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
      return <LazyPanel><RulesPanel onDirtyChange={onDirtyChange} /></LazyPanel>;
    case "memories":
      return <LazyPanel><MemoriesPanel onDirtyChange={onDirtyChange} /></LazyPanel>;
    case "subagents":
      return <LazyPanel><SubagentsPanel /></LazyPanel>;
    case "automations":
      return <LazyPanel><AutomationsPanel /></LazyPanel>;
    case "mcp":
      return <LazyPanel><McpPanel /></LazyPanel>;
    case "tools":
      return <LazyPanel><ToolsPanel /></LazyPanel>;
    // settings 由 App 层拦截走设置中心模态，不再进侧栏
    default:
      return <UnknownPanel panel={panel} />;
  }
}

function UnknownPanel({ panel }: { panel: SP }) {
  const { t } = useTranslation();
  return <div className="p-3 text-xs text-content-4">{t("sidebarPanel.unknownPanel", { panel })}</div>;
}
