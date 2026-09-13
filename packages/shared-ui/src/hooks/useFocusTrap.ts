import { useEffect, useRef, type RefObject } from "react";

const FOCUSABLE_SELECTOR =
  'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [href], [tabindex]:not([tabindex="-1"])';

/**
 * 全局 trap 栈：嵌套模态各自持有 active trap 时，Esc / Tab 只由栈顶
 * （最后激活）的 trap 响应，避免按一次 Esc 两层同时关闭。清理按标识
 * splice，栈中某项先卸载（非 FIFO）也不影响栈顶判定。
 */
const trapStack: object[] = [];

export interface UseFocusTrapOptions {
  /** 是否激活（如对话框 open 态）。从激活变为非激活时归还焦点。默认 true。 */
  active?: boolean;
  /** Esc 按下时回调（已 preventDefault）；busy 等场景由调用方决定忽略。 */
  onEscape?: () => void;
}

/**
 * 模态对话框焦点陷阱：
 * - 激活时保存当前焦点（渲染期捕获，autoFocus 在 commit 阶段先生效，
 *   effect 里再读 activeElement 拿到的已是对话框内元素）；
 * - 激活后若焦点不在容器内，聚焦容器内第一个可聚焦元素；
 * - Tab / Shift+Tab 在容器内循环；
 * - 嵌套模态时 Esc / Tab 只由栈顶（最后激活）的 trap 响应；
 * - 失活或卸载时把焦点归还触发元素。
 */
export function useFocusTrap(
  containerRef: RefObject<HTMLElement | null>,
  options: UseFocusTrapOptions = {},
): void {
  const { active = true, onEscape } = options;
  const onEscapeRef = useRef(onEscape);
  onEscapeRef.current = onEscape;
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const wasActiveRef = useRef(false);

  if (active && !wasActiveRef.current && typeof document !== "undefined") {
    const el = document.activeElement;
    previousFocusRef.current =
      el instanceof HTMLElement && !containerRef.current?.contains(el) ? el : null;
  }
  wasActiveRef.current = active;

  useEffect(() => {
    if (!active) return undefined;
    const container = containerRef.current;
    const previousFocus = previousFocusRef.current;
    const stackEntry: object = {};
    trapStack.push(stackEntry);

    // 初始焦点：autoFocus 已落进容器则不动，否则聚焦第一个可聚焦元素；
    // 无可聚焦元素时兜底聚焦容器本身（OverlayFrame 内容容器带 tabIndex=-1）
    const activeEl = document.activeElement;
    if (container && !(activeEl instanceof HTMLElement && container.contains(activeEl))) {
      (container.querySelector<HTMLElement>(FOCUSABLE_SELECTOR) ?? container).focus();
    }

    const handleKeyDown = (event: KeyboardEvent) => {
      if (trapStack[trapStack.length - 1] !== stackEntry) return;
      if (event.key === "Escape") {
        event.preventDefault();
        onEscapeRef.current?.();
        return;
      }
      if (event.key !== "Tab") return;
      const focusable = containerRef.current?.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR);
      if (!focusable?.length) return;
      const first = focusable[0]!;
      const last = focusable[focusable.length - 1]!;
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      const stackIndex = trapStack.indexOf(stackEntry);
      if (stackIndex !== -1) trapStack.splice(stackIndex, 1);
      if (previousFocus?.isConnected) previousFocus.focus();
    };
  }, [active, containerRef]);
}
