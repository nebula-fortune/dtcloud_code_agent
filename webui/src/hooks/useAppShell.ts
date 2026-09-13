import { useEffect, useState } from "react";
import { useShellState } from "@dtcloud/shared-ui/shell/shellState";
import { loadPersisted, savePersisted } from "@dtcloud/shared-ui/shell/storage";
import { sidebarPersistence } from "../lib/sidebarState";
import type { SidebarPanel } from "../types";

export type BottomTab = "diff" | "review";
export type AppModal = "palette" | "shortcuts" | "settings";

/**
 * App 壳状态：sidebarMode/activePanel/bottomTab/modal 由 shared shellReducer 驱动；
 * 侧栏切片（mode + panel）同步落盘到 dtcloud-code.sidebar.v1。
 * 初始值用 lazy useState 只读一次 localStorage（reducer 是唯一事实来源，
 * 因此不走 usePersistedState，避免双状态源）。
 */
export function useAppShell() {
  const [initial] = useState(() => loadPersisted(sidebarPersistence));
  const { state, actions } = useShellState<SidebarPanel, BottomTab, AppModal>({
    sidebarMode: initial.mode,
    activePanel: initial.panel,
    bottomTab: null,
    modal: null,
  });

  useEffect(() => {
    savePersisted(sidebarPersistence, { mode: state.sidebarMode, panel: state.activePanel });
  }, [state.sidebarMode, state.activePanel]);

  return { state, actions };
}
