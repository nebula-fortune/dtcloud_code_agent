import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ToastContext, ToastViewport, useToastQueue } from "@dtcloud/shared-ui/components/Toast";

/** webui 的 Toast 薄壳：队列与视觉栈都在 @dtcloud/shared-ui，这里只包
 *  Context 并注入端内 i18n 的关闭按钮文案。 */
export function ToastProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const { items: toasts, toast, dismiss, pause, resume } = useToastQueue();

  return (
    <ToastContext.Provider value={{ toast }}>
      {children}
      <ToastViewport
        items={toasts}
        dismiss={dismiss}
        pause={pause}
        resume={resume}
        closeLabel={t("app.closeNotice")}
      />
    </ToastContext.Provider>
  );
}
