import {
  cloneElement,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type HTMLAttributes,
  type ReactElement,
} from "react";
import { createPortal } from "react-dom";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";

export interface TooltipProps {
  content: string;
  /** 单个触发元素；aria-describedby 经 cloneElement 接线，hover/focus 均触发。 */
  children: ReactElement;
  side?: "top" | "bottom" | "left" | "right";
  /** 显示延迟；默认 300ms。 */
  delayMs?: number;
  /**
   * 追加到包裹 span 的 class。触发元素是绝对定位（如输入框内密码显隐按钮）
   * 时，用它把定位 class 移到 wrapper 上，避免触发元素脱离文档流后
   * wrapper 矩形塌缩为 0×0。
   */
  wrapperClassName?: string;
}

type Side = NonNullable<TooltipProps["side"]>;

/** 触发元素与 tooltip 的间距。 */
const GAP_PX = 5;

/** 视口边缘留白：翻转/钳制后 tip 至少离边缘这么远。 */
const VIEWPORT_EDGE_PX = 8;

interface TooltipPosition {
  top: number;
  left: number;
  /** 定位用 transform（围绕计算点对齐），不参与进出场动画。 */
  transform: string;
}

/** 居中轴（translateX/Y(-50%)）的钳制：半宽超出视口时贴边。 */
function clampCentered(point: number, tipSize: number, viewport: number): number {
  const half = tipSize / 2;
  return Math.min(Math.max(point, VIEWPORT_EDGE_PX + half), viewport - VIEWPORT_EDGE_PX - half);
}

/**
 * side 是首选方向：该侧放不下时翻转到对侧，两侧都放不下时退回首选方向
 * 并由 clampCentered 钳制在视口内（小窗口下宁可贴边也不丢失内容）。
 */
function positionFor(rect: DOMRect, side: Side, tipWidth: number, tipHeight: number): TooltipPosition {
  if (side === "left" || side === "right") {
    const wantRight = side === "right";
    const roomRight = rect.right + GAP_PX + tipWidth <= window.innerWidth - VIEWPORT_EDGE_PX;
    const roomLeft = rect.left - GAP_PX - tipWidth >= VIEWPORT_EDGE_PX;
    const useRight = wantRight ? roomRight || !roomLeft : !roomLeft && roomRight;
    const top = clampCentered(rect.top + rect.height / 2, tipHeight, window.innerHeight);
    return useRight
      ? { top, left: rect.right + GAP_PX, transform: "translateY(-50%)" }
      : { top, left: rect.left - GAP_PX, transform: "translate(-100%, -50%)" };
  }
  const wantBottom = side === "bottom";
  const roomBottom = rect.bottom + GAP_PX + tipHeight <= window.innerHeight - VIEWPORT_EDGE_PX;
  const roomTop = rect.top - GAP_PX - tipHeight >= VIEWPORT_EDGE_PX;
  const useBottom = wantBottom ? roomBottom || !roomTop : !roomTop && roomBottom;
  const left = clampCentered(rect.left + rect.width / 2, tipWidth, window.innerWidth);
  return useBottom
    ? { top: rect.bottom + GAP_PX, left, transform: "translateX(-50%)" }
    : { top: rect.top - GAP_PX, left, transform: "translate(-50%, -100%)" };
}

/**
 * 轻量 tooltip：portal 到 document.body + fixed 定位（按触发元素
 * getBoundingClientRect 计算），因此不被 overflow 容器裁剪。
 * hover/focus 延迟显示，移出/失焦/Esc 隐藏；显示期间滚动（capture 阶段）
 * 或窗口 resize 直接关闭（比跟随重定位简单，且滚动中 tooltip 本就应退场）。
 *
 * 已知限制：不做跟随滚动重定位——显示期间滚动（capture 阶段）或窗口 resize
 * 直接关闭（比跟随重定位简单，且滚动中 tooltip 本就应退场）。贴边时自动翻转
 * 到对侧（见 positionFor）。
 */
export function Tooltip({ content, children, side = "top", delayMs = 300, wrapperClassName = "" }: TooltipProps) {
  const id = useId();
  const reduced = usePrefersReducedMotion();
  const [visible, setVisible] = useState(false);
  const [entered, setEntered] = useState(false);
  const [position, setPosition] = useState<TooltipPosition | null>(null);
  const showTimerRef = useRef<number | undefined>(undefined);
  const wrapperRef = useRef<HTMLSpanElement>(null);
  const tipRef = useRef<HTMLSpanElement>(null);

  const show = () => {
    window.clearTimeout(showTimerRef.current);
    showTimerRef.current = window.setTimeout(() => setVisible(true), delayMs);
  };
  const hide = () => {
    window.clearTimeout(showTimerRef.current);
    setVisible(false);
  };

  useEffect(() => () => window.clearTimeout(showTimerRef.current), []);

  // 显示时定位 + 进场：reflow 后切终止态触发 opacity transition
  useLayoutEffect(() => {
    if (!visible) {
      setEntered(false);
      setPosition(null);
      return;
    }
    const rect = wrapperRef.current?.getBoundingClientRect();
    if (rect) {
      // tip 与本 effect 同一 commit 渲染（visible 时 portal），此处可直接量宽高做翻转判定
      const tip = tipRef.current;
      setPosition(positionFor(rect, side, tip?.offsetWidth ?? 0, tip?.offsetHeight ?? 0));
    }
    if (reduced) {
      setEntered(true);
      return;
    }
    void tipRef.current?.offsetWidth;
    setEntered(true);
  }, [visible, reduced, side]);

  useEffect(() => {
    if (!visible) return undefined;
    const close = () => setVisible(false);
    // capture 阶段消费 Esc：模态的 keydown 监听同样挂在 window（冒泡、注册更早），
    // 仅 stopPropagation 不足以阻止同节点监听，capture + stopPropagation 才能
    // 让 tooltip 拦截 Esc，避免连模态一起关闭
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        close();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [visible]);

  const childDescribedBy = (children.props as HTMLAttributes<HTMLElement>)["aria-describedby"];
  const describedBy = visible ? [childDescribedBy, id].filter(Boolean).join(" ") : childDescribedBy;
  const trigger = cloneElement(
    children as ReactElement<HTMLAttributes<HTMLElement>>,
    { "aria-describedby": describedBy },
  );

  return (
    <span
      ref={wrapperRef}
      className={`inline-flex ${wrapperClassName}`}
      onMouseEnter={show}
      onMouseLeave={hide}
      onFocus={show}
      onBlur={hide}
    >
      {trigger}
      {visible && createPortal(
        <span
          ref={tipRef}
          role="tooltip"
          id={id}
          className="pointer-events-none fixed z-tooltip whitespace-nowrap rounded-md border border-border-2 bg-surface-4 px-2 py-1 text-xs text-content-1 shadow-sm"
          style={{
            top: position?.top ?? 0,
            left: position?.left ?? 0,
            transform: position?.transform,
            opacity: entered ? 1 : 0,
            transition: reduced ? "none" : "opacity var(--duration-fast) var(--ease-enter)",
          }}
        >
          {content}
        </span>,
        document.body,
      )}
    </span>
  );
}
