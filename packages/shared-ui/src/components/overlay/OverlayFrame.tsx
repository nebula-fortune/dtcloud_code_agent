import {
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type HTMLAttributes,
  type ReactNode,
} from "react";
import { useFocusTrap } from "../../hooks/useFocusTrap";

/** 退场窗口与 design-tokens motion.durationNormal（200ms）保持一致。 */
const EXIT_MS = 200;

/**
 * 读取 prefers-reduced-motion 并跟随系统切换。
 * jsdom 与旧浏览器没有 window.matchMedia，按 false（不减免）处理。
 */
export function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-reduced-motion: reduce)").matches
      : false,
  );

  useLayoutEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return undefined;
    const mql = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onChange = (event: MediaQueryListEvent) => setReduced(event.matches);
    mql.addEventListener?.("change", onChange);
    return () => mql.removeEventListener?.("change", onChange);
  }, []);

  return reduced;
}

export interface OverlayFrameProps {
  open: boolean;
  onClose: () => void;
  labelledBy?: string;
  label?: string;
  describedBy?: string;
  /** 内容容器进入前的 transform（进场起点 / 退场终点），如 "translateY(100%)"。 */
  hiddenTransform: string;
  /** backdrop 追加 class（对齐方式、内边距；Modal 居中 / Sheet 贴底）。 */
  backdropClassName?: string;
  /** 内容容器 className（尺寸 + 皮肤）。 */
  className?: string;
  /** 内容容器追加 style（Sheet 拖动时覆盖 transform/transition）。 */
  contentStyle?: CSSProperties;
  /** 内容容器额外属性（Sheet 的触摸拖动手势）。 */
  contentProps?: HTMLAttributes<HTMLDivElement>;
  children: ReactNode;
}

/**
 * Modal/Sheet 共用的遮罩骨架：半透明 backdrop（点自身关闭）+ 焦点陷阱 +
 * Esc 监听（仅 open 时挂载）+ 进出场 transition 状态机。
 *
 * 动画策略：隐藏态先挂载，layout effect 里强制 reflow 后切到终止态触发
 * CSS transition（jsdom 中 effect 同步完成，测试无需推进计时器即可见）。
 * 关闭时保留挂载一个 durationNormal 窗口播完退场再卸载；reduced-motion
 * 下跳过 transition 并立即卸载。
 */
export function OverlayFrame({
  open,
  onClose,
  labelledBy,
  label,
  describedBy,
  hiddenTransform,
  backdropClassName = "",
  className = "",
  contentStyle,
  contentProps,
  children,
}: OverlayFrameProps) {
  const reduced = usePrefersReducedMotion();
  const [render, setRender] = useState(open);
  const [entered, setEntered] = useState(false);
  const contentRef = useRef<HTMLDivElement>(null);
  const exitTimerRef = useRef<number | undefined>(undefined);

  useFocusTrap(contentRef, { active: open && render, onEscape: onClose });

  useLayoutEffect(() => {
    if (open) {
      window.clearTimeout(exitTimerRef.current);
      setRender(true);
      if (reduced) setEntered(true);
      return undefined;
    }
    setEntered(false);
    if (!render) return undefined;
    if (reduced) {
      setRender(false);
      return undefined;
    }
    exitTimerRef.current = window.setTimeout(() => setRender(false), EXIT_MS);
    return () => window.clearTimeout(exitTimerRef.current);
  }, [open, render, reduced]);

  useLayoutEffect(() => {
    if (open && render && !reduced && !entered) {
      void contentRef.current?.offsetWidth;
      setEntered(true);
    }
  }, [open, render, reduced, entered]);

  if (!render) return null;

  const easing = open ? "var(--ease-enter)" : "var(--ease-exit)";
  const transition = reduced
    ? "none"
    : `opacity var(--duration-normal) ${easing}, transform var(--duration-normal) ${easing}`;

  return (
    <div
      className={`fixed inset-0 z-modal flex bg-black/60 backdrop-blur-[1px] ${backdropClassName}`}
      style={{ opacity: entered ? 1 : 0, transition: reduced ? "none" : `opacity var(--duration-normal) ${easing}` }}
      onClick={(event) => {
        // 点遮罩自身 = 关闭；点击内容区不冒泡到这里（target 不同）
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        {...contentProps}
        ref={contentRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={labelledBy}
        aria-label={label}
        aria-describedby={describedBy}
        className={className}
        style={{
          opacity: entered ? 1 : 0,
          transform: entered ? "none" : hiddenTransform,
          transition,
          ...contentStyle,
        }}
      >
        {children}
      </div>
    </div>
  );
}
