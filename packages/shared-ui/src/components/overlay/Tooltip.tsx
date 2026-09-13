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
import { usePrefersReducedMotion } from "./OverlayFrame";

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

interface TooltipPosition {
  top: number;
  left: number;
  /** 定位用 transform（围绕计算点对齐），不参与进出场动画。 */
  transform: string;
}

function positionFor(rect: DOMRect, side: Side): TooltipPosition {
  switch (side) {
    case "bottom":
      return { top: rect.bottom + GAP_PX, left: rect.left + rect.width / 2, transform: "translateX(-50%)" };
    case "left":
      return { top: rect.top + rect.height / 2, left: rect.left - GAP_PX, transform: "translate(-100%, -50%)" };
    case "right":
      return { top: rect.top + rect.height / 2, left: rect.right + GAP_PX, transform: "translateY(-50%)" };
    case "top":
      return { top: rect.top - GAP_PX, left: rect.left + rect.width / 2, transform: "translate(-50%, -100%)" };
  }
}

/**
 * 轻量 tooltip：portal 到 document.body + fixed 定位（按触发元素
 * getBoundingClientRect 计算），因此不被 overflow 容器裁剪。
 * hover/focus 延迟显示，移出/失焦/Esc 隐藏；显示期间滚动（capture 阶段）
 * 或窗口 resize 直接关闭（比跟随重定位简单，且滚动中 tooltip 本就应退场）。
 *
 * 已知限制：不做视口边缘翻转（flip）——side 是请求方向，贴边时可能超出
 * 视口；当前调用点（ActivityBar 右侧、面板工具栏上方）空间充足，需要时再加。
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
    if (rect) setPosition(positionFor(rect, side));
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
