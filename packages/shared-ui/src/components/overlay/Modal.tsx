import type { ReactNode } from "react";
import { OverlayFrame } from "./OverlayFrame";

export interface ModalProps {
  open: boolean;
  onClose: () => void;
  /** aria-labelledby（指向内容里的标题元素 id）。 */
  labelledBy?: string;
  /** 或 aria-label（无可见标题时）。 */
  label?: string;
  /** aria-describedby（补充说明元素 id）。 */
  describedBy?: string;
  children: ReactNode;
  /** 宽度档位：sm=max-w-sm / md=max-w-md / lg=max-w-lg / xl=max-w-4xl；默认 sm。 */
  size?: "sm" | "md" | "lg" | "xl";
  /** 垂直定位：center 居中（默认）；top 顶部 12vh（命令面板等需要接近顶部的场景）。 */
  position?: "center" | "top";
  /**
   * 内容容器皮肤 class；提供时替换默认皮肤
   * （rounded-lg border border-border-1 bg-surface shadow-lg），
   * 结构性 class（w-full、尺寸档、overflow-hidden）始终保留。
   * 迁移既有对话框时用它保持原视觉。
   */
  className?: string;
}

const SIZE_CLASSES: Record<NonNullable<ModalProps["size"]>, string> = {
  sm: "max-w-sm",
  md: "max-w-md",
  lg: "max-w-lg",
  xl: "max-w-4xl",
};

const DEFAULT_SKIN = "rounded-lg border border-border-1 bg-surface shadow-lg";

const POSITION_CLASSES: Record<NonNullable<ModalProps["position"]>, string> = {
  center: "items-center justify-center px-4",
  top: "items-start justify-center px-4 pt-[12vh]",
};

/**
 * 统一模态原语：z-modal 遮罩（半透明黑 + 点击关闭）、焦点陷阱（打开聚焦容器内
 * 首个可聚焦元素、关闭归还触发元素）、Esc 关闭、进出场 transition
 * （token motion 值，prefers-reduced-motion 时跳过）。
 *
 * 使用方式二选一：持续挂载并切换 open（有退场动画），或条件渲染
 * （open 恒为 true，卸载即关闭——ConfirmDialog 等现有调用方保持此语义）。
 */
export function Modal({
  open,
  onClose,
  labelledBy,
  label,
  describedBy,
  children,
  size = "sm",
  position = "center",
  className,
}: ModalProps) {
  return (
    <OverlayFrame
      open={open}
      onClose={onClose}
      labelledBy={labelledBy}
      label={label}
      describedBy={describedBy}
      hiddenTransform="translateY(8px) scale(0.96)"
      backdropClassName={POSITION_CLASSES[position]}
      className={`w-full overflow-hidden ${SIZE_CLASSES[size]} ${className ?? DEFAULT_SKIN}`}
    >
      {children}
    </OverlayFrame>
  );
}
