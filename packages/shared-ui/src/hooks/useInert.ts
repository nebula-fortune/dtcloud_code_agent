import { useEffect, type RefObject } from "react";

/**
 * 条件激活时给元素设置 inert + aria-hidden（不可聚焦、读屏跳过），
 * 失活时移除。用于 overlay 侧栏/抽屉打开期间的背景主区：
 * 视觉上被遮罩盖住不够，键盘 Tab 与读屏也不应落入背景。
 *
 * 属性型实现（而非 useState 重渲染）：inert 是元素属性，直接写 DOM
 * 与 webui 原内联 effect 行为一致，不触发额外 render。
 */
export function useInert(ref: RefObject<HTMLElement | null>, active: boolean): void {
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (active) {
      el.setAttribute("inert", "");
      el.setAttribute("aria-hidden", "true");
    } else {
      el.removeAttribute("inert");
      el.removeAttribute("aria-hidden");
    }
  }, [ref, active]);
}
