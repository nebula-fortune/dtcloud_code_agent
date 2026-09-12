import { useCallback, useState } from "react";

export type BottomPanelTab = "diff" | "review";

// 规范键名（此前误含 U+2026 省略号——审查 B14）；旧键迁移读取一次。
const HEIGHT_STORAGE_KEY = "webui.bottomPanel.height";
const LEGACY_HEIGHT_STORAGE_KEY = "webui.…ight";
const MIN_HEIGHT = 120;
const MAX_HEIGHT_RATIO = 0.7;

function clampHeight(height: number): number {
  const max = Math.max(MIN_HEIGHT, Math.floor(window.innerHeight * MAX_HEIGHT_RATIO));
  return Math.min(Math.max(height, MIN_HEIGHT), max);
}

function loadHeight(): number {
  try {
    let raw = localStorage.getItem(HEIGHT_STORAGE_KEY);
    if (raw === null) {
      // 旧损坏键迁移：读一次搬到新键后清掉。
      raw = localStorage.getItem(LEGACY_HEIGHT_STORAGE_KEY);
      if (raw !== null) {
        localStorage.setItem(HEIGHT_STORAGE_KEY, raw);
        localStorage.removeItem(LEGACY_HEIGHT_STORAGE_KEY);
      }
    }
    if (raw) return clampHeight(Number.parseInt(raw, 10) || DEFAULT_HEIGHT);
  } catch {
    /* localStorage 不可用时走默认 */
  }
  return DEFAULT_HEIGHT;
}

const DEFAULT_HEIGHT = 280;

/** webui 底部面板状态：激活 tab + 持久化高度（clamp 120px..70vh）。 */
export function useBottomPanel() {
  const [activeTab, setActiveTab] = useState<BottomPanelTab | null>(null);
  const [height, setHeight] = useState<number>(loadHeight);

  const resize = useCallback((delta: number) => {
    setHeight((prev) => {
      const next = clampHeight(prev + delta);
      try {
        localStorage.setItem(HEIGHT_STORAGE_KEY, String(next));
      } catch {
        /* 写入失败不致命，内存态仍生效 */
      }
      return next;
    });
  }, []);

  const close = useCallback(() => setActiveTab(null), []);

  return { activeTab, setActiveTab, height, resize, close };
}
