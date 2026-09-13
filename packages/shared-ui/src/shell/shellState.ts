import { useMemo, useReducer } from "react";

export type SidebarMode = "full" | "compact" | "hidden";

/**
 * 泛型 shell 状态机：panel/bottomTab/modal 的具体取值由端决定，
 * 泛型化为 string 子类型，两端各自收窄。
 */
export interface ShellState<P extends string, B extends string, M extends string> {
  sidebarMode: SidebarMode;
  activePanel: P;
  bottomTab: B | null;
  modal: M | null;
}

export type ShellAction<P extends string, B extends string, M extends string> =
  | { type: "cycleSidebar" }
  | { type: "collapseSidebar" }
  | { type: "selectPanel"; panel: P }
  | { type: "openPanel"; panel: P }
  | { type: "setSidebarMode"; mode: SidebarMode }
  | { type: "toggleBottomTab"; tab: B }
  | { type: "openBottomTab"; tab: B }
  | { type: "closeBottom" }
  | { type: "openModal"; modal: M }
  | { type: "closeModal" }
  | { type: "escape" };

/**
 * 纯函数 reducer。no-op 场景返回原 state 引用，方便调用方用引用比较跳过渲染。
 *
 * 语义对齐 webui App.tsx 现状：
 * - cycleSidebar：full → compact → hidden → full（Ctrl+B）
 * - selectPanel：已 full 且同面板 → 收起到 compact；否则切面板并置 full
 * - escape：模态打开 → 关模态；否则 full → compact；其余 no-op
 */
export function shellReducer<P extends string, B extends string, M extends string>(
  state: ShellState<P, B, M>,
  action: ShellAction<P, B, M>,
): ShellState<P, B, M> {
  switch (action.type) {
    case "cycleSidebar":
      return {
        ...state,
        sidebarMode:
          state.sidebarMode === "full"
            ? "compact"
            : state.sidebarMode === "compact"
              ? "hidden"
              : "full",
      };
    case "collapseSidebar":
      return state.sidebarMode === "full" ? { ...state, sidebarMode: "compact" } : state;
    case "selectPanel":
      return state.sidebarMode === "full" && state.activePanel === action.panel
        ? { ...state, sidebarMode: "compact" }
        : { ...state, activePanel: action.panel, sidebarMode: "full" };
    case "openPanel":
      return { ...state, activePanel: action.panel, sidebarMode: "full" };
    case "setSidebarMode":
      return state.sidebarMode === action.mode
        ? state
        : { ...state, sidebarMode: action.mode };
    case "toggleBottomTab":
      return { ...state, bottomTab: state.bottomTab === action.tab ? null : action.tab };
    case "openBottomTab":
      return state.bottomTab === action.tab ? state : { ...state, bottomTab: action.tab };
    case "closeBottom":
      return state.bottomTab === null ? state : { ...state, bottomTab: null };
    case "openModal":
      return { ...state, modal: action.modal };
    case "closeModal":
      return state.modal === null ? state : { ...state, modal: null };
    case "escape":
      if (state.modal !== null) return { ...state, modal: null };
      if (state.sidebarMode === "full") return { ...state, sidebarMode: "compact" };
      return state;
  }
}

/** 与 ShellAction 对齐的便捷方法集（dispatch 薄封装）。 */
export interface ShellActions<P extends string, B extends string, M extends string> {
  cycleSidebar(): void;
  collapseSidebar(): void;
  selectPanel(panel: P): void;
  openPanel(panel: P): void;
  setSidebarMode(mode: SidebarMode): void;
  toggleBottomTab(tab: B): void;
  openBottomTab(tab: B): void;
  closeBottom(): void;
  openModal(modal: M): void;
  closeModal(): void;
  escape(): void;
}

export interface UseShellStateResult<P extends string, B extends string, M extends string> {
  state: ShellState<P, B, M>;
  actions: ShellActions<P, B, M>;
}

/** useReducer 封装 + useCallback 便捷方法；dispatch 稳定，actions 对象仅创建一次。 */
export function useShellState<P extends string, B extends string, M extends string>(
  initial: ShellState<P, B, M>,
): UseShellStateResult<P, B, M> {
  const [state, dispatch] = useReducer(shellReducer<P, B, M>, initial);

  const actions = useMemo<ShellActions<P, B, M>>(
    () => ({
      cycleSidebar: () => dispatch({ type: "cycleSidebar" }),
      collapseSidebar: () => dispatch({ type: "collapseSidebar" }),
      selectPanel: (panel) => dispatch({ type: "selectPanel", panel }),
      openPanel: (panel) => dispatch({ type: "openPanel", panel }),
      setSidebarMode: (mode) => dispatch({ type: "setSidebarMode", mode }),
      toggleBottomTab: (tab) => dispatch({ type: "toggleBottomTab", tab }),
      openBottomTab: (tab) => dispatch({ type: "openBottomTab", tab }),
      closeBottom: () => dispatch({ type: "closeBottom" }),
      openModal: (modal) => dispatch({ type: "openModal", modal }),
      closeModal: () => dispatch({ type: "closeModal" }),
      escape: () => dispatch({ type: "escape" }),
    }),
    [],
  );

  return { state, actions };
}
