import { useCallback, useEffect, useRef, useState } from "react";
import type { BottomPanelTab, SidebarPanel } from "../types";
import { isCompactLayout, useResponsiveLayout } from "./useResponsiveLayout";

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);

export function useWorkspaceLayout() {
  const compactLayout = useResponsiveLayout();
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>(() => (
    typeof window !== "undefined" && isCompactLayout(window.innerWidth) ? null : "explorer"
  ));
  const [activeBottomPanel, setActiveBottomPanel] = useState<BottomPanelTab | null>(null);
  const [sidebarWidth, setSidebarWidth] = useState(280);
  const [chatWidth, setChatWidth] = useState(420);
  const [bottomPanelHeight, setBottomPanelHeight] = useState(288);
  const previousCompactLayout = useRef(compactLayout);

  useEffect(() => {
    if (compactLayout && !previousCompactLayout.current) setActiveSidebar(null);
    previousCompactLayout.current = compactLayout;
  }, [compactLayout]);

  const handlePanelClick = useCallback((panel: SidebarPanel) => {
    setActiveSidebar((current) => current === panel ? null : panel);
  }, []);
  const resizeSidebar = useCallback((delta: number) => {
    setSidebarWidth((width) => clamp(width + delta, 180, 480));
  }, []);
  const resizeChat = useCallback((delta: number) => {
    setChatWidth((width) => clamp(width - delta, 280, 700));
  }, []);
  const resizeBottomPanel = useCallback((delta: number) => {
    setBottomPanelHeight((height) => clamp(height - delta, 100, 600));
  }, []);

  return {
    compactLayout,
    activeSidebar,
    setActiveSidebar,
    activeBottomPanel,
    setActiveBottomPanel,
    sidebarWidth,
    chatWidth,
    bottomPanelHeight,
    handlePanelClick,
    resizeSidebar,
    resizeChat,
    resizeBottomPanel,
  };
}
