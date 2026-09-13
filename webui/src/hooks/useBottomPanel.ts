import { useCallback } from "react";
import { usePersistedState } from "@dtcloud/shared-ui/shell/storage";

export type BottomPanelTab = "diff" | "review";

// 规范键名（此前误含 U+2026 省略号——审查 B14）；旧键迁移读取一次。
const HEIGHT_STORAGE_KEY = "webui.bottomPanel.height";
const LEGACY_HEIGHT_STORAGE_KEY = "webui.…ight";
const MIN_HEIGHT = 120;
const MAX_HEIGHT_RATIO = 0.7;
const DEFAULT_HEIGHT = 280;

function clampHeight(height: number): number {
  const max = Math.max(MIN_HEIGHT, Math.floor(window.innerHeight * MAX_HEIGHT_RATIO));
  return Math.min(Math.max(height, MIN_HEIGHT), max);
}

/**
 * webui 底部面板持久化高度（clamp 120px..70vh）。
 * 历史值是裸数字字符串（"280"），JSON.parse 后得 number，故 parse 校验 number；
 * 序列化保持 String(value) 与存量数据兼容。激活 tab 由 shell reducer 管理（useAppShell）。
 */
export function useBottomPanelHeight() {
  const [height, setHeight] = usePersistedState<number>({
    key: HEIGHT_STORAGE_KEY,
    legacyKeys: [LEGACY_HEIGHT_STORAGE_KEY],
    parse: (raw) => (typeof raw === "number" && Number.isFinite(raw) ? clampHeight(raw) : null),
    defaultValue: () => DEFAULT_HEIGHT,
    serialize: (value) => String(value),
  });

  const resize = useCallback(
    (delta: number) => {
      setHeight((prev) => clampHeight(prev + delta));
    },
    [setHeight],
  );

  return { height, resize };
}
