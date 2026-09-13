import { useRef, useState, type ReactNode, type TouchEvent } from "react";
import { OverlayFrame } from "./OverlayFrame";

export interface SheetProps {
  open: boolean;
  onClose: () => void;
  /** aria-labelledby（指向内容里的标题元素 id）。 */
  labelledBy?: string;
  /** 或 aria-label（无可见标题时）。 */
  label?: string;
  children: ReactNode;
  /** 内容容器追加 class。 */
  className?: string;
}

/** 下滑超过该距离（px）松手即关闭，否则回弹。 */
const DRAG_CLOSE_PX = 80;

/**
 * 移动端底部抽屉：从底部滑入、顶部圆角，点 backdrop 或下滑超过 80px 关闭。
 * 遮罩/焦点陷阱/Esc/进出场动画复用 OverlayFrame；拖动中禁用 transition
 * 跟随手指，松手回弹或走 onClose。
 */
export function Sheet({ open, onClose, labelledBy, label, children, className = "" }: SheetProps) {
  const [dragY, setDragY] = useState<number | null>(null);
  const dragStartY = useRef<number | null>(null);

  const onTouchStart = (event: TouchEvent<HTMLDivElement>) => {
    dragStartY.current = event.touches[0]?.clientY ?? null;
  };
  const onTouchMove = (event: TouchEvent<HTMLDivElement>) => {
    if (dragStartY.current === null) return;
    const delta = (event.touches[0]?.clientY ?? 0) - dragStartY.current;
    // 只允许向下拖（上推不越界）
    setDragY(Math.max(0, delta));
  };
  const onTouchEnd = () => {
    if (dragY !== null && dragY > DRAG_CLOSE_PX) onClose();
    setDragY(null);
    dragStartY.current = null;
  };

  return (
    <OverlayFrame
      open={open}
      onClose={onClose}
      labelledBy={labelledBy}
      label={label}
      hiddenTransform="translateY(100%)"
      backdropClassName="items-end justify-center"
      className={`max-h-[70vh] w-full overflow-y-auto rounded-t-xl border-t border-border-1 bg-surface pb-[env(safe-area-inset-bottom)] shadow-lg ${className}`}
      contentStyle={dragY !== null ? { transform: `translateY(${dragY}px)`, transition: "none" } : undefined}
      contentProps={{ onTouchStart, onTouchMove, onTouchEnd }}
    >
      {children}
    </OverlayFrame>
  );
}
