import { useState, useCallback, createContext, useContext, type ReactNode } from "react";
import { Icon } from "./Icons";

type ToastType = "success" | "error" | "info" | "warning";

interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
}

interface ToastContextValue {
  toast: (message: string, type?: ToastType) => void;
}

const ToastContext = createContext<ToastContextValue>({ toast: () => {} });

// Context hooks intentionally share this module with their provider.
// eslint-disable-next-line react-refresh/only-export-components
export function useToast() {
  return useContext(ToastContext);
}

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const idRef = useState(() => ({ current: 0 }))[0];

  const toast = useCallback((message: string, type: ToastType = "info") => {
    const id = ++idRef.current;
    setToasts((prev) => [...prev, { id, type, message }]);
    setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 3000);
  }, [idRef]);

  const colors: Record<ToastType, string> = {
    success: "var(--color-success)",
    error: "var(--color-danger)",
    info: "var(--color-info)",
    warning: "var(--color-warning)",
  };

  const iconNames: Record<ToastType, "check" | "error" | "alert" | "alert"> = {
    success: "check",
    error: "error",
    info: "alert",
    warning: "alert",
  };

  return (
    <ToastContext.Provider value={{ toast }}>
      {children}
      <div className="fixed top-14 right-4 z-[100] flex flex-col gap-2">
        {toasts.map((t) => (
          <div
            key={t.id}
            className="flex items-center gap-2 px-4 py-2.5 bg-surface border border-border rounded shadow-md text-sm text-content overlay-enter"
            style={{ borderLeftWidth: "3px", borderLeftColor: colors[t.type] }}
          >
            <span style={{ color: colors[t.type] }}>
              <Icon name={iconNames[t.type]} size={16} />
            </span>
            <span>{t.message}</span>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}
