import { useEffect, useLayoutEffect, useState, type RefObject } from "react";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";

export type AnchorSide = "bottom-start" | "bottom-end" | "top-start";

/** 锚定浮层与锚点的间距。 */
export const ANCHOR_GAP_PX = 4;
/** 视口边缘 clamp 留白。 */
export const VIEWPORT_EDGE_PX = 8;

export interface AnchoredOverlayOptions {
  open: boolean;
  onClose: () => void;
  /** 浮层内容容器（测量尺寸 + 判定外点）。 */
  containerRef: RefObject<HTMLElement | null>;
  /** 右键菜单模式：光标坐标。 */
  anchorPoint?: { x: number; y: number };
  /** 按钮锚定模式：触发元素（Esc 关闭时焦点还原到它；点它不判定为外点）。 */
  anchorRef?: RefObject<HTMLElement | null>;
  /** anchorRef 模式的对齐；默认 bottom-start。 */
  anchorSide?: AnchorSide;
}

export interface AnchoredOverlayResult {
  /** clamp 后的 fixed 定位；未就绪（未测量）时为 null。 */
  position: { left: number; top: number } | null;
  /** 进场终止态（opacity transition 触发用）。 */
  entered: boolean;
}

/**
 * Menu/Popover 共用的锚定浮层行为：fixed 定位（anchorPoint 光标 或
 * anchorRef 按钮 + side 对齐）、视口边缘 clamp、进场 opacity transition
 * （reduced-motion 跳过）、pointerdown 外点 / scroll(capture) / resize /
 * Esc 关闭（Esc 时焦点还原到 anchorRef 触发元素；点击触发元素本身不算外点，
 * 由调用方处理 toggle）。
 */
export function useAnchoredOverlay({
  open,
  onClose,
  containerRef,
  anchorPoint,
  anchorRef,
  anchorSide = "bottom-start",
}: AnchoredOverlayOptions): AnchoredOverlayResult {
  const reduced = usePrefersReducedMotion();
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);
  const [entered, setEntered] = useState(false);

  const pointX = anchorPoint?.x;
  const pointY = anchorPoint?.y;

  useLayoutEffect(() => {
    if (!open) {
      setEntered(false);
      setPosition(null);
      return;
    }
    const container = containerRef.current;
    if (!container) return;
    const size = container.getBoundingClientRect();
    let left = pointX ?? 0;
    let top = pointY ?? 0;
    if ((pointX === undefined || pointY === undefined) && anchorRef?.current) {
      const anchor = anchorRef.current.getBoundingClientRect();
      if (anchorSide === "bottom-start") {
        left = anchor.left;
        top = anchor.bottom + ANCHOR_GAP_PX;
      } else if (anchorSide === "bottom-end") {
        left = anchor.right - size.width;
        top = anchor.bottom + ANCHOR_GAP_PX;
      } else {
        left = anchor.left;
        top = anchor.top - ANCHOR_GAP_PX - size.height;
      }
    }
    setPosition({
      left: Math.max(VIEWPORT_EDGE_PX, Math.min(left, window.innerWidth - size.width - VIEWPORT_EDGE_PX)),
      top: Math.max(VIEWPORT_EDGE_PX, Math.min(top, window.innerHeight - size.height - VIEWPORT_EDGE_PX)),
    });
    if (reduced) {
      setEntered(true);
      return;
    }
    // 强制 reflow 后切终止态，触发 opacity transition（jsdom 中同步完成）
    void container.offsetWidth;
    setEntered(true);
  }, [open, pointX, pointY, anchorRef, anchorSide, reduced, containerRef]);

  useEffect(() => {
    if (!open) return undefined;
    const onPointerDown = (event: Event) => {
      const target = event.target as Node;
      if (containerRef.current?.contains(target)) return;
      if (anchorRef?.current?.contains(target)) return;
      onClose();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      onClose();
      anchorRef?.current?.focus();
    };
    const close = () => onClose();
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [open, onClose, containerRef, anchorRef]);

  return { position, entered };
}
