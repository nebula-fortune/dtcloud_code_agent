import { useCallback, useEffect, useRef } from "react";
import { useShellState, type ShellActions, type ShellState } from "@dtcloud/shared-ui/shell/shellState";
import type { BottomPanelTab, SidebarPanel } from "../types";
import { isCompactLayout, useResponsiveLayout } from "./useResponsiveLayout";

/**
 * desktop 壳模态：命令面板（文件/命令两种模式）与快捷键说明。
 * UnsavedChangesDialog 携带文件路径 payload 且属于编辑器关闭流程，
 * 不进 shell modal，由 App 本地 state 管理。
 */
export type ShellModal = "paletteFile" | "paletteCommand" | "shortcuts";

export type AppShellState = ShellState<SidebarPanel, BottomPanelTab, ShellModal>;
export type AppShellActions = ShellActions<SidebarPanel, BottomPanelTab, ShellModal>;

function initialShellState(): AppShellState {
  const compact = typeof window !== "undefined" && isCompactLayout(window.innerWidth);
  return {
    sidebarMode: compact ? "hidden" : "full",
    activePanel: "explorer",
    bottomTab: null,
    modal: null,
  };
}

export interface UseAppShellResult {
  compactLayout: boolean;
  state: AppShellState;
  actions: AppShellActions;
  /** sidebarMode === "full" 时的活动面板，否则 null（对齐旧 activeSidebar 语义）。 */
  activeSidebar: SidebarPanel | null;
  /** null = 收起侧栏；面板 id = 打开并展开。 */
  setActiveSidebar: (panel: SidebarPanel | null) => void;
  /** ActivityBar 点击：同面板且已展开 → 收起，否则切换并展开。 */
  handlePanelClick: (panel: SidebarPanel) => void;
  /** Ctrl+B：展开中 → 收起；否则回到 explorer。 */
  toggleSidebar: () => void;
  activeBottomPanel: BottomPanelTab | null;
  setActiveBottomPanel: (tab: BottomPanelTab | null) => void;
  /** Ctrl+J：终端面板 toggle。 */
  toggleTerminal: () => void;
  paletteOpen: boolean;
  paletteMode: "file" | "command";
  openPalette: (mode: "file" | "command") => void;
  shortcutsOpen: boolean;
  openShortcuts: () => void;
  closeModal: () => void;
}

/**
 * desktop 通用壳状态：侧栏可见性（full/hidden，desktop 不用 compact 档）、
 * 底部面板 tab、壳模态。工作区特有布局（分栏尺寸、聊天栏、keep-alive）
 * 仍在 useWorkspaceLayout / useBottomPanelKeepAlive。
 */
export function useAppShell(): UseAppShellResult {
  const compactLayout = useResponsiveLayout();
  const { state, actions } = useShellState<SidebarPanel, BottomPanelTab, ShellModal>(initialShellState());

  // 进入窄屏时收起侧栏（overlay 模式避免挤压主区）
  const previousCompactLayout = useRef(compactLayout);
  useEffect(() => {
    if (compactLayout && !previousCompactLayout.current) actions.setSidebarMode("hidden");
    previousCompactLayout.current = compactLayout;
  }, [compactLayout, actions]);

  const activeSidebar = state.sidebarMode === "full" ? state.activePanel : null;

  // 回调需要读取最新侧栏状态但保持引用稳定（键盘监听不反复解绑），镜像到 ref。
  const activeSidebarRef = useRef(activeSidebar);
  useEffect(() => {
    activeSidebarRef.current = activeSidebar;
  }, [activeSidebar]);

  const setActiveSidebar = useCallback(
    (panel: SidebarPanel | null) => {
      if (panel === null) actions.setSidebarMode("hidden");
      else actions.openPanel(panel);
    },
    [actions],
  );

  const handlePanelClick = useCallback(
    (panel: SidebarPanel) => {
      if (activeSidebarRef.current === panel) actions.setSidebarMode("hidden");
      else actions.openPanel(panel);
    },
    [actions],
  );

  const toggleSidebar = useCallback(() => {
    if (activeSidebarRef.current !== null) actions.setSidebarMode("hidden");
    else actions.openPanel("explorer");
  }, [actions]);

  const setActiveBottomPanel = useCallback(
    (tab: BottomPanelTab | null) => {
      if (tab === null) actions.closeBottom();
      else actions.openBottomTab(tab);
    },
    [actions],
  );

  const toggleTerminal = useCallback(() => actions.toggleBottomTab("terminal"), [actions]);

  const openPalette = useCallback(
    (mode: "file" | "command") => actions.openModal(mode === "command" ? "paletteCommand" : "paletteFile"),
    [actions],
  );
  const openShortcuts = useCallback(() => actions.openModal("shortcuts"), [actions]);
  const closeModal = useCallback(() => actions.closeModal(), [actions]);

  return {
    compactLayout,
    state,
    actions,
    activeSidebar,
    setActiveSidebar,
    handlePanelClick,
    toggleSidebar,
    activeBottomPanel: state.bottomTab,
    setActiveBottomPanel,
    toggleTerminal,
    paletteOpen: state.modal === "paletteFile" || state.modal === "paletteCommand",
    paletteMode: state.modal === "paletteCommand" ? "command" : "file",
    openPalette,
    shortcutsOpen: state.modal === "shortcuts",
    openShortcuts,
    closeModal,
  };
}
