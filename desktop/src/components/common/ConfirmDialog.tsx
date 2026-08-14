import { useId, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { ConfirmState } from "./useConfirm";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { useFocusTrap } from "@dtcloud/shared-ui/hooks/useFocusTrap";

interface DialogProps {
  state: ConfirmState;
  onResult: (ok: boolean) => void;
  /** 可选：子元素覆盖默认内容（一般不用） */
  children?: ReactNode;
}

/** 确认对话框 UI（受控，由 useConfirm 驱动） */
export function ConfirmDialog({ state, onResult }: DialogProps) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDivElement>(null);
  const onResultRef = useRef(onResult);
  onResultRef.current = onResult;
  // message 即主文案（见 useConfirm 注释），同时充当对话框标题
  const messageId = useId();

  useFocusTrap(dialogRef, {
    active: state.open,
    onEscape: () => onResultRef.current(false),
  });

  if (!state.open) return null;

  const cancelText = state.cancelText ?? t("common.cancel");
  const confirmText = state.confirmText ?? t("common.confirm");

  return (
    <div
      className="fixed inset-0 z-sticky flex items-center justify-center bg-black/60 px-4 backdrop-blur-[1px]"
      onClick={(e) => {
        // 点遮罩 = 取消
        if (e.target === e.currentTarget) onResult(false);
      }}
    >
      <div
        ref={dialogRef}
        className="w-full max-w-sm overflow-hidden rounded-md border border-border-light bg-surface"
        style={{ boxShadow: "var(--shadow-md)" }}
        role="dialog"
        aria-modal="true"
        aria-labelledby={messageId}
      >
        <div className="flex gap-3 p-5">
          <div className={`grid h-8 w-8 shrink-0 place-items-center rounded-md ${state.danger ? "bg-danger/10 text-danger" : "bg-primary-light text-primary"}`}>
            <Icon name={state.danger ? "alert" : "helpCircle"} size={17} />
          </div>
          <p id={messageId} className="pt-1 text-sm font-medium leading-6 text-content whitespace-pre-wrap">
            {state.message}
          </p>
        </div>
        <div className="flex justify-end gap-2 border-t border-border bg-base/40 px-4 py-3">
          <button
            type="button"
            autoFocus={state.danger}
            onClick={() => onResult(false)}
            className="h-8 rounded border border-border px-3 text-xs font-medium text-content-2 hover:bg-surface-2 hover:text-content"
          >
            {cancelText}
          </button>
          <button
            type="button"
            autoFocus={!state.danger}
            onClick={() => onResult(true)}
            className="h-8 rounded px-3 text-xs font-semibold text-white"
            style={{ background: state.danger ? "var(--color-danger)" : "var(--color-primary)" }}
          >
            {confirmText}
          </button>
        </div>
      </div>
    </div>
  );
}
