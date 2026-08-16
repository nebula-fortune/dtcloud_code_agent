import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ToastContext, ToastViewport, useToastQueue } from "@dtcloud/shared-ui/components/Toast";

/** desktop 的 Toast 薄壳：队列与视觉栈都在 @dtcloud/shared-ui（此前本端
 *  自维护一份近似实现且已漂移：z-[100] 而非 z-toast、非规范类名），现在
 *  只包 Context 并注入端内 i18n 的关闭按钮文案。 */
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
        closeLabel={t("common.close")}
      />
    </ToastContext.Provider>
  );
}
