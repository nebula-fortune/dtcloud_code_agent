import { useState, useCallback, useRef, type ReactNode } from "react";
import { Icon } from "./Icons";
import { ToastContext, type ToastType } from "./useToast";

interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
}

// 颜色和图标映射提到模块级，避免 ToastProvider 每次重渲染重建字面量
const COLORS: Record<ToastType, string> = {
  success: "var(--color-success)",
  error: "var(--color-danger)",
  info: "var(--color-info)",
  warning: "var(--color-warning)",
};

const ICON_NAMES: Record<ToastType, "check" | "error" | "alert" | "alert"> = {
  success: "check",
  error: "error",
  info: "alert",
  warning: "alert",
};

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  // 用 useRef 持有自增 id（之前用 useState hack，语义混乱）
  const idRef = useRef(0);

  const toast = useCallback((message: string, type: ToastType = "info") => {
    const id = ++idRef.current;
    setToasts((prev) => [...prev, { id, type, message }]);
    setTimeout(() => {
      setToasts((prev) => prev.filter((tt) => tt.id !== id));
    }, 3000);
  }, []);

  return (
    <ToastContext.Provider value={{ toast }}>
      {children}
      <div className="fixed top-14 right-4 z-[100] flex flex-col gap-2">
        {toasts.map((t) => (
          <div
            key={t.id}
            className="flex items-center gap-2 px-4 py-2.5 bg-surface border border-border rounded shadow-md text-sm text-content overlay-enter"
            style={{ borderLeftWidth: "3px", borderLeftColor: COLORS[t.type] }}
          >
            <span style={{ color: COLORS[t.type] }}>
              <Icon name={ICON_NAMES[t.type]} size={16} />
            </span>
            <span>{t.message}</span>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}
