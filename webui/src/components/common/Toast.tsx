import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ToastContext, useToastQueue, type ToastType } from "@dtcloud/shared-ui/components/Toast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

// 颜色和图标映射提到模块级，避免 ToastProvider 每次重渲染重建字面量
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

/**
 * webui 的 Toast 包装：队列逻辑在 @dtcloud/shared-ui 的 useToastQueue，
 * 这里只保留端内视觉（右上角浮层、左缘类型色条）。与 desktop 的
 * 包装方式一致，类名走 canonical token。
 */
export function ToastProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const { items: toasts, toast, dismiss, pause, resume } = useToastQueue();

  return (
    <ToastContext.Provider value={{ toast }}>
      {children}
      <div className="fixed right-3 top-14 z-toast flex w-[min(420px,calc(100vw-24px))] flex-col gap-2" aria-live="polite">
        {toasts.map((item) => (
          <div
            key={item.id}
            role={item.type === "error" ? "alert" : "status"}
            onMouseEnter={() => pause(item.id)}
            onMouseLeave={() => resume(item.id)}
            className="overlay-enter flex min-h-11 items-start gap-3 rounded-md border border-border-1 bg-surface px-3 py-2.5 text-sm text-content-1"
            style={{ borderLeftWidth: "3px", borderLeftColor: COLORS[item.type], boxShadow: "var(--shadow-md)" }}
          >
            <span className="mt-0.5 shrink-0" style={{ color: COLORS[item.type] }}>
              <Icon name={ICON_NAMES[item.type]} size={16} />
            </span>
            <span className="min-w-0 flex-1 break-words leading-5">{item.message}</span>
            {item.count > 1 && <span className="shrink-0 rounded bg-surface-3 px-1.5 py-0.5 text-[10px] font-semibold text-content-3"><span aria-hidden="true">×</span>{item.count}</span>}
            <button type="button" onClick={() => dismiss(item.id)} className="grid h-6 w-6 shrink-0 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content-1" aria-label={t("app.closeNotice")}>
              <Icon name="close" size={13} />
            </button>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}
