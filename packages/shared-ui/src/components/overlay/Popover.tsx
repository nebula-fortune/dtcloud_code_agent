import { useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useAnchoredOverlay, type AnchorSide } from "./anchoredOverlay";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";

export interface PopoverProps {
  open: boolean;
  onClose: () => void;
  /** 触发元素（定位锚点；Esc 关闭时焦点还原到它；点它不算外点）。 */
  anchorRef: RefObject<HTMLElement | null>;
  /** 对齐；默认 bottom-start。 */
  anchorSide?: AnchorSide;
  /** 自定义内容（非菜单项列表的场景，如功能网格）。 */
  children: ReactNode;
  /** aria-label（无可见标题时）。 */
  label?: string;
  /** 内容容器追加 class。 */
  className?: string;
}

/**
 * 锚定浮层（自定义内容）：portal + fixed 定位 + 视口 clamp，Esc / 外点 /
 * 滚动关闭。非模态语义：打开时焦点进容器本身（tabIndex=-1），Tab 不圈禁，
 * Esc 关闭并还原焦点到触发元素。皮肤与 Menu 一致，z-index 用 dropdown 档。
 */
export function Popover({
  open,
  onClose,
  anchorRef,
  anchorSide = "bottom-start",
  children,
  label,
  className = "",
}: PopoverProps) {
  const reduced = usePrefersReducedMotion();
  const containerRef = useRef<HTMLDivElement>(null);
  const { position, entered } = useAnchoredOverlay({
    open,
    onClose,
    containerRef,
    anchorRef,
    anchorSide,
  });

  // 打开时焦点进容器（可读性 + Esc 可达；内容内控件仍由用户 Tab 进入）
  useLayoutEffect(() => {
    if (open) containerRef.current?.focus();
  }, [open]);

  if (!open) return null;

  return createPortal(
    <div
      ref={containerRef}
      role="dialog"
      aria-label={label}
      tabIndex={-1}
      className={`fixed z-dropdown rounded-md border border-border-1 bg-surface text-content-1 shadow-md outline-none ${className}`}
      style={{
        left: position?.left ?? 0,
        top: position?.top ?? 0,
        opacity: entered && position ? 1 : 0,
        transition: reduced ? "none" : "opacity var(--duration-fast) var(--ease-enter)",
      }}
    >
      {children}
    </div>,
    document.body,
  );
}
