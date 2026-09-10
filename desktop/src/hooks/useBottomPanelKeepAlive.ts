import { useEffect, useState } from "react";
import type { BottomPanelTab } from "../types";

/** 有状态流面板：首次激活后常驻渲染（hidden 而非卸载）。
 *  终端面板卸载会杀掉全部 PTY、审查面板卸载会中断流式结果，
 *  切 tab / 关闭底部面板都必须保活，仅应用退出才销毁。 */
export const KEEP_ALIVE_TABS = ["terminal", "review"] as const;
export type KeepAliveTab = (typeof KEEP_ALIVE_TABS)[number];

function isKeepAliveTab(tab: BottomPanelTab | null): tab is KeepAliveTab {
  return tab === "terminal" || tab === "review";
}

/** 跟踪哪些 keep-alive 面板已被激活过；返回的集合只增不减。 */
export function useBottomPanelKeepAlive(active: BottomPanelTab | null): ReadonlySet<KeepAliveTab> {
  const [visited, setVisited] = useState<ReadonlySet<KeepAliveTab>>(() => new Set());
  useEffect(() => {
    if (!isKeepAliveTab(active)) return;
    setVisited((prev) => (prev.has(active) ? prev : new Set(prev).add(active)));
  }, [active]);
  return visited;
}
