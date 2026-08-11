import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";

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
