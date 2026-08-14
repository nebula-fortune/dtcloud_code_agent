import { useCallback, useEffect, useRef, useState } from "react";
import type { BottomPanelTab, SidebarPanel } from "../types";
import { isCompactLayout, useResponsiveLayout } from "./useResponsiveLayout";

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);

// 布局尺寸（px）的可调范围，持久化读取时同样按此 clamp，防止脏数据撑破布局。
export const LAYOUT_SIZE_LIMITS = {
  sidebarWidth: { min: 180, max: 480, fallback: 280 },
  chatWidth: { min: 280, max: 700, fallback: 420 },
  bottomPanelHeight: { min: 100, max: 600, fallback: 288 },
} as const;

const LAYOUT_STORAGE_KEYS = {
  sidebarWidth: "dtcloud-layout-sidebar-width",
  chatWidth: "dtcloud-layout-chat-width",
  bottomPanelHeight: "dtcloud-layout-bottom-height",
} as const;

type LayoutSizeKey = keyof typeof LAYOUT_SIZE_LIMITS;

function readPersistedSize(key: LayoutSizeKey): number {
  const { min, max, fallback } = LAYOUT_SIZE_LIMITS[key];
  try {
    if (typeof window === "undefined") return fallback;
    const raw = window.localStorage.getItem(LAYOUT_STORAGE_KEYS[key]);
    if (raw === null) return fallback;
    const value = Number(raw);
    if (!Number.isFinite(value)) return fallback;
    return clamp(value, min, max);
  } catch {
    // localStorage 被禁用/抛错时回退默认值，布局仍可用。
    return fallback;
  }
}

function persistSize(key: LayoutSizeKey, value: number) {
  try {
    if (typeof window === "undefined") return;
    window.localStorage.setItem(LAYOUT_STORAGE_KEYS[key], String(value));
  } catch {
    // 隐私模式或配额满时静默降级为不持久化。
  }
}

export function useWorkspaceLayout() {
  const compactLayout = useResponsiveLayout();
  const [activeSidebar, setActiveSidebar] = useState<SidebarPanel | null>(() => (
    typeof window !== "undefined" && isCompactLayout(window.innerWidth) ? null : "explorer"
  ));
  const [activeBottomPanel, setActiveBottomPanel] = useState<BottomPanelTab | null>(null);
  const [sidebarWidth, setSidebarWidth] = useState(() => readPersistedSize("sidebarWidth"));
  const [chatWidth, setChatWidth] = useState(() => readPersistedSize("chatWidth"));
  const [chatVisible, setChatVisible] = useState(true);
  const [bottomPanelHeight, setBottomPanelHeight] = useState(() => readPersistedSize("bottomPanelHeight"));
  const previousCompactLayout = useRef(compactLayout);

  useEffect(() => {
    if (compactLayout && !previousCompactLayout.current) setActiveSidebar(null);
    previousCompactLayout.current = compactLayout;
  }, [compactLayout]);

  useEffect(() => { persistSize("sidebarWidth", sidebarWidth); }, [sidebarWidth]);
  useEffect(() => { persistSize("chatWidth", chatWidth); }, [chatWidth]);
  useEffect(() => { persistSize("bottomPanelHeight", bottomPanelHeight); }, [bottomPanelHeight]);

  const handlePanelClick = useCallback((panel: SidebarPanel) => {
    setActiveSidebar((current) => current === panel ? null : panel);
  }, []);
  const toggleChat = useCallback(() => {
    setChatVisible((current) => !current);
  }, []);
  const resizeSidebar = useCallback((delta: number) => {
    setSidebarWidth((width) => clamp(width + delta, LAYOUT_SIZE_LIMITS.sidebarWidth.min, LAYOUT_SIZE_LIMITS.sidebarWidth.max));
  }, []);
  const resizeChat = useCallback((delta: number) => {
    setChatWidth((width) => clamp(width - delta, LAYOUT_SIZE_LIMITS.chatWidth.min, LAYOUT_SIZE_LIMITS.chatWidth.max));
  }, []);
  const resizeBottomPanel = useCallback((delta: number) => {
    setBottomPanelHeight((height) => clamp(height - delta, LAYOUT_SIZE_LIMITS.bottomPanelHeight.min, LAYOUT_SIZE_LIMITS.bottomPanelHeight.max));
  }, []);

  return {
    compactLayout,
    activeSidebar,
    setActiveSidebar,
    activeBottomPanel,
    setActiveBottomPanel,
    sidebarWidth,
    chatWidth,
    chatVisible,
    bottomPanelHeight,
    handlePanelClick,
    resizeSidebar,
    resizeChat,
    resizeBottomPanel,
    toggleChat,
  };
}
