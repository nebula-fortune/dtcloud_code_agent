import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { Icon } from "./Icons";

export type ToastType = "success" | "error" | "info" | "warning";

export interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
  count: number;
}

export interface ToastContextValue {
  toast: (message: string, type?: ToastType) => void;
}

export const ToastContext = createContext<ToastContextValue>({ toast: () => {} });

export function useToast() {
  return useContext(ToastContext);
}

export function useToastQueue(durationMs = 4000) {
  const [items, setItems] = useState<ToastItem[]>([]);
  const itemsRef = useRef<ToastItem[]>([]);
  const idRef = useRef(0);
  const timersRef = useRef<Map<number, number>>(new Map());

  const update = useCallback((next: ToastItem[]) => {
    itemsRef.current = next;
    setItems(next);
  }, []);

  const dismiss = useCallback((id: number) => {
    const timer = timersRef.current.get(id);
    if (timer !== undefined) window.clearTimeout(timer);
    timersRef.current.delete(id);
    update(itemsRef.current.filter((item) => item.id !== id));
  }, [update]);

  const resume = useCallback((id: number) => {
    const current = timersRef.current.get(id);
    if (current !== undefined) window.clearTimeout(current);
    timersRef.current.set(id, window.setTimeout(() => dismiss(id), durationMs));
  }, [dismiss, durationMs]);

  const pause = useCallback((id: number) => {
    const timer = timersRef.current.get(id);
    if (timer !== undefined) window.clearTimeout(timer);
    timersRef.current.delete(id);
  }, []);

  const toast = useCallback((message: string, type: ToastType = "info") => {
    const existing = itemsRef.current.find((item) => item.message === message && item.type === type);
    if (existing) {
      update(itemsRef.current.map((item) => item.id === existing.id ? { ...item, count: item.count + 1 } : item));
      resume(existing.id);
      return;
    }
    const id = ++idRef.current;
    update([...itemsRef.current, { id, type, message, count: 1 }]);
    resume(id);
  }, [resume, update]);

  useEffect(() => () => {
    timersRef.current.forEach((timer) => window.clearTimeout(timer));
    timersRef.current.clear();
  }, []);

  return { items, toast, dismiss, pause, resume };
}

// 颜色和图标映射提到模块级，避免 ToastViewport 每次重渲染重建字面量。
const COLORS: Record<ToastType, string> = {
  success: "var(--color-success)",
  error: "var(--color-danger)",
  info: "var(--color-info)",
  warning: "var(--color-warning)",
};

const ICON_NAMES: Record<ToastType, "check" | "error" | "alert"> = {
  success: "check",
  error: "error",
  info: "alert",
  warning: "alert",
};

export interface ToastViewportProps {
  items: ToastItem[];
  dismiss: (id: number) => void;
  pause: (id: number) => void;
  resume: (id: number) => void;
  /** 关闭按钮 aria-label。两端 i18n 命名空间不同（webui `app.closeNotice` /
   *  desktop `common.close`），本组件不依赖 i18n，由调用方传 t(...) 结果。 */
  closeLabel: string;
}

/**
 * Toast 视觉栈（右上角浮层、左缘类型色条、悬停/聚焦暂停、重复计数）。
 * 队列逻辑在 `useToastQueue`；两端 ToastProvider 只需包 Context 并渲染
 * 本组件，视觉与类名（canonical token + `z-toast`）单一来源——此前两端
 * 各自维护一份近似实现，desktop 侧已漂移（z-[100]、非规范类名）。
 */
export function ToastViewport({ items, dismiss, pause, resume, closeLabel }: ToastViewportProps) {
  return (
    <div
      className="fixed right-3 top-14 z-toast flex w-[min(420px,calc(100vw-24px))] flex-col gap-2"
    >
      {items.map((item) => (
        <div
          key={item.id}
          role={item.type === "error" ? "alert" : "status"}
          onMouseEnter={() => pause(item.id)}
          onMouseLeave={() => resume(item.id)}
          onFocus={() => pause(item.id)}
          onBlur={() => resume(item.id)}
          className="overlay-enter flex min-h-11 items-start gap-3 rounded-md border border-border-1 bg-surface px-3 py-2.5 text-sm text-content-1"
          style={{ borderLeftWidth: "3px", borderLeftColor: COLORS[item.type], boxShadow: "var(--shadow-md)" }}
        >
          <span className="mt-0.5 shrink-0" style={{ color: COLORS[item.type] }}>
            <Icon name={ICON_NAMES[item.type]} size={16} />
          </span>
          <span className="min-w-0 flex-1 break-words leading-5">{item.message}</span>
          {item.count > 1 && (
            <span className="shrink-0 rounded bg-surface-3 px-1.5 py-0.5 text-xs font-semibold text-content-3">
              <span aria-hidden="true">×</span>
              {item.count}
            </span>
          )}
          <button
            type="button"
            onClick={() => dismiss(item.id)}
            className="grid h-6 w-6 shrink-0 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content-1"
            aria-label={closeLabel}
          >
            <Icon name="close" size={13} />
          </button>
        </div>
      ))}
    </div>
  );
}
