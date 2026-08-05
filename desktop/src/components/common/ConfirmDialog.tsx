import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { ConfirmState } from "./useConfirm";

interface DialogProps {
  state: ConfirmState;
  onResult: (ok: boolean) => void;
  /** 可选：子元素覆盖默认内容（一般不用） */
  children?: ReactNode;
}

/** 确认对话框 UI（受控，由 useConfirm 驱动） */
export function ConfirmDialog({ state, onResult }: DialogProps) {
  const { t } = useTranslation();
  if (!state.open) return null;

  const cancelText = state.cancelText ?? t("common.cancel");
  const confirmText = state.confirmText ?? t("common.confirm");

  return (
    <div
      className="fixed inset-0 flex items-center justify-center z-[200] bg-black/40"
      role="dialog"
      aria-modal="true"
      aria-labelledby="confirm-dialog-message"
      onClick={(e) => {
        // 点遮罩 = 取消
        if (e.target === e.currentTarget) onResult(false);
      }}
    >
      <div className="w-full max-w-sm mx-4 bg-surface border border-border rounded-lg shadow-xl">
        <div className="p-4">
          <p id="confirm-dialog-message" className="text-sm text-content whitespace-pre-wrap">
            {state.message}
          </p>
        </div>
        <div className="flex justify-end gap-2 px-4 py-3 border-t border-border">
          <button
            type="button"
            onClick={() => onResult(false)}
            className="px-3 py-1.5 text-xs rounded border border-border text-content-2 hover:bg-surface-2"
          >
            {cancelText}
          </button>
          <button
            type="button"
            autoFocus
            onClick={() => onResult(true)}
            className="px-3 py-1.5 text-xs rounded text-white"
            style={{ background: state.danger ? "var(--color-danger)" : "var(--color-primary)" }}
          >
            {confirmText}
          </button>
        </div>
      </div>
    </div>
  );
}
