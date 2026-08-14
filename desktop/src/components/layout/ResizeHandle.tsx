import { useCallback, useEffect, useRef, useState } from "react";
import type { MouseEvent as ReactMouseEvent } from "react";
import { useTranslation } from "react-i18next";

// 面板拖拽调整大小的手柄：horizontal = 左右拖（列宽），vertical = 上下拖（行高）
export function ResizeHandle({ onResize, direction }: { onResize: (delta: number) => void; direction: "horizontal" | "vertical" }) {
  const { t } = useTranslation();
  const startRef = useRef(0);
  const [dragging, setDragging] = useState(false);

  // 全局 mousemove/mouseup 监听挂在 effect 上：cleanup 保证拖拽中组件卸载时
  // 监听器和 body 样式立即移除，不会残留到下一次 mouseup。
  useEffect(() => {
    if (!dragging) return undefined;

    const handleMouseMove = (e: globalThis.MouseEvent) => {
      const current = direction === "horizontal" ? e.clientX : e.clientY;
      onResize(current - startRef.current);
      startRef.current = current;
    };
    const handleMouseUp = () => setDragging(false);

    document.addEventListener("mousemove", handleMouseMove);
    document.addEventListener("mouseup", handleMouseUp);
    document.body.style.cursor = direction === "horizontal" ? "col-resize" : "row-resize";
    document.body.style.userSelect = "none";

    return () => {
      document.removeEventListener("mousemove", handleMouseMove);
      document.removeEventListener("mouseup", handleMouseUp);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
  }, [dragging, direction, onResize]);

  const handleMouseDown = useCallback((e: ReactMouseEvent) => {
    e.preventDefault();
    startRef.current = direction === "horizontal" ? e.clientX : e.clientY;
    setDragging(true);
  }, [direction]);

  return (
    <div
      onMouseDown={handleMouseDown}
      onKeyDown={(e) => {
        const negative = direction === "horizontal" ? e.key === "ArrowLeft" : e.key === "ArrowUp";
        const positive = direction === "horizontal" ? e.key === "ArrowRight" : e.key === "ArrowDown";
        if (!negative && !positive) return;
        e.preventDefault();
        onResize(negative ? -12 : 12);
      }}
      role="separator"
      aria-label={direction === "horizontal" ? t("app.resizeHorizontal") : t("app.resizeVertical")}
      aria-orientation={direction === "horizontal" ? "vertical" : "horizontal"}
      tabIndex={0}
      className={`shrink-0 bg-border transition-colors hover:bg-primary focus-visible:bg-primary ${
        direction === "horizontal" ? "w-1 cursor-col-resize" : "h-1 cursor-row-resize"
      }`}
    />
  );
}
