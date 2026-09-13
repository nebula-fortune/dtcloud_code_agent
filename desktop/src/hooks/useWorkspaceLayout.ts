import { useCallback, useState } from "react";
import { usePersistedState } from "@dtcloud/shared-ui/shell/storage";

const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);

// 布局尺寸（px）的可调范围，持久化读取时同样按此 clamp，防止脏数据撑破布局。
export const LAYOUT_SIZE_LIMITS = {
  sidebarWidth: { min: 180, max: 480, fallback: 280 },
  chatWidth: { min: 280, max: 700, fallback: 420 },
  bottomPanelHeight: { min: 100, max: 600, fallback: 288 },
} as const;

type LayoutSizeKey = keyof typeof LAYOUT_SIZE_LIMITS;

// localStorage key 与值格式（裸数字字符串，如 "320"）沿用历史版本，已有用户数据不受影响。
const LAYOUT_STORAGE_KEYS: Record<LayoutSizeKey, string> = {
  sidebarWidth: "dtcloud-layout-sidebar-width",
  chatWidth: "dtcloud-layout-chat-width",
  bottomPanelHeight: "dtcloud-layout-bottom-height",
};

function sizeOptions(key: LayoutSizeKey) {
  const { min, max, fallback } = LAYOUT_SIZE_LIMITS[key];
  return {
    key: LAYOUT_STORAGE_KEYS[key],
    parse: (raw: unknown) =>
      typeof raw === "number" && Number.isFinite(raw) ? clamp(raw, min, max) : null,
    defaultValue: () => fallback,
    serialize: String,
  };
}

/**
 * 工作区布局：三栏尺寸（持久化）与聊天栏可见性。
 * 侧栏/底部面板/模态等通用壳状态在 useAppShell；窄屏检测在 useResponsiveLayout。
 */
export function useWorkspaceLayout() {
  const [sidebarWidth, setSidebarWidth] = usePersistedState<number>(sizeOptions("sidebarWidth"));
  const [chatWidth, setChatWidth] = usePersistedState<number>(sizeOptions("chatWidth"));
  const [bottomPanelHeight, setBottomPanelHeight] = usePersistedState<number>(sizeOptions("bottomPanelHeight"));
  const [chatVisible, setChatVisible] = useState(true);

  const toggleChat = useCallback(() => {
    setChatVisible((current) => !current);
  }, []);
  const resizeSidebar = useCallback((delta: number) => {
    setSidebarWidth((width) => clamp(width + delta, LAYOUT_SIZE_LIMITS.sidebarWidth.min, LAYOUT_SIZE_LIMITS.sidebarWidth.max));
  }, [setSidebarWidth]);
  const resizeChat = useCallback((delta: number) => {
    setChatWidth((width) => clamp(width - delta, LAYOUT_SIZE_LIMITS.chatWidth.min, LAYOUT_SIZE_LIMITS.chatWidth.max));
  }, [setChatWidth]);
  const resizeBottomPanel = useCallback((delta: number) => {
    setBottomPanelHeight((height) => clamp(height - delta, LAYOUT_SIZE_LIMITS.bottomPanelHeight.min, LAYOUT_SIZE_LIMITS.bottomPanelHeight.max));
  }, [setBottomPanelHeight]);

  return {
    sidebarWidth,
    chatWidth,
    chatVisible,
    bottomPanelHeight,
    resizeSidebar,
    resizeChat,
    resizeBottomPanel,
    toggleChat,
  };
}
