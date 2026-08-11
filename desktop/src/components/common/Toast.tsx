import { useState, useCallback, useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "./Icons";
import { ToastContext, type ToastType } from "./useToast";

interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
  count: number;
}

const TOAST_DURATION_MS = 4000;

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
  const { t } = useTranslation();
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastsRef = useRef<ToastItem[]>([]);
  const idRef = useRef(0);
  const timersRef = useRef<Map<number, number>>(new Map());

  const updateToasts = useCallback((next: ToastItem[]) => {
    toastsRef.current = next;
    setToasts(next);
  }, []);

  const dismiss = useCallback((id: number) => {
    const timer = timersRef.current.get(id);
    if (timer !== undefined) window.clearTimeout(timer);
    timersRef.current.delete(id);
    updateToasts(toastsRef.current.filter((item) => item.id !== id));
  }, [updateToasts]);

  const scheduleDismiss = useCallback((id: number) => {
    const current = timersRef.current.get(id);
    if (current !== undefined) window.clearTimeout(current);
    timersRef.current.set(id, window.setTimeout(() => dismiss(id), TOAST_DURATION_MS));
  }, [dismiss]);

  const toast = useCallback((message: string, type: ToastType = "info") => {
    const existing = toastsRef.current.find((item) => item.message === message && item.type === type);
    if (existing) {
      updateToasts(toastsRef.current.map((item) => item.id === existing.id ? { ...item, count: item.count + 1 } : item));
      scheduleDismiss(existing.id);
      return;
    }
    const id = ++idRef.current;
    updateToasts([...toastsRef.current, { id, type, message, count: 1 }]);
    scheduleDismiss(id);
  }, [scheduleDismiss, updateToasts]);

  useEffect(() => () => {
    timersRef.current.forEach((timer) => window.clearTimeout(timer));
    timersRef.current.clear();
  }, []);

  return (
    <ToastContext.Provider value={{ toast }}>
      {children}
      <div className="fixed right-3 top-14 z-[100] flex w-[min(420px,calc(100vw-24px))] flex-col gap-2" aria-live="polite">
        {toasts.map((item) => (
          <div
            key={item.id}
            role={item.type === "error" ? "alert" : "status"}
            onMouseEnter={() => {
              const timer = timersRef.current.get(item.id);
              if (timer !== undefined) window.clearTimeout(timer);
              timersRef.current.delete(item.id);
            }}
            onMouseLeave={() => scheduleDismiss(item.id)}
            className="overlay-enter flex min-h-11 items-start gap-3 rounded-md border border-border bg-surface px-3 py-2.5 text-sm text-content"
            style={{ borderLeftWidth: "3px", borderLeftColor: COLORS[item.type], boxShadow: "var(--shadow-md)" }}
          >
            <span className="mt-0.5 shrink-0" style={{ color: COLORS[item.type] }}>
              <Icon name={ICON_NAMES[item.type]} size={16} />
            </span>
            <span className="min-w-0 flex-1 break-words leading-5">{item.message}</span>
            {item.count > 1 && <span className="shrink-0 rounded bg-surface-3 px-1.5 py-0.5 text-[10px] font-semibold text-muted">×{item.count}</span>}
            <button type="button" onClick={() => dismiss(item.id)} className="grid h-6 w-6 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content" aria-label={t("common.close")}>
              <Icon name="close" size={13} />
            </button>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}
