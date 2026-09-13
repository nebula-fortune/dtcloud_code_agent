import { useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { ConfirmState } from "../hooks/useConfirm";
import { Icon } from "./Icons";
import { Modal } from "./overlay/Modal";

interface ConfirmDialogProps {
  state: ConfirmState;
  onResult: (ok: boolean) => void;
}

/**
 * 确认对话框 UI（受控，由 useConfirm 驱动，desktop/webui 共用）。
 * 骨架走 Modal 原语；保持"关闭即卸载"语义（不播退场动画），
 * 皮肤 class 与迁移前一致（rounded-md / border-border-light / shadow-md）。
 */
export function ConfirmDialog({ state, onResult }: ConfirmDialogProps) {
  const { t } = useTranslation();
  const onResultRef = useRef(onResult);
  onResultRef.current = onResult;
  // message 即主文案（见 useConfirm 注释），同时充当对话框标题
  const messageId = useId();
  const descriptionId = useId();

  if (!state.open) return null;

  const cancelText = state.cancelText ?? t("common.cancel");
  const confirmText = state.confirmText ?? t("common.confirm");

  return (
    <Modal
      open
      onClose={() => onResultRef.current(false)}
      labelledBy={messageId}
      describedBy={state.description ? descriptionId : undefined}
      size="sm"
      className="rounded-md border border-border-light bg-surface shadow-md"
    >
      <div className="flex gap-3 p-5 pb-4">
        <div className={`grid h-8 w-8 shrink-0 place-items-center rounded-md ${state.danger ? "bg-danger/10 text-danger" : "bg-primary-light text-primary"}`}>
          <Icon name={state.danger ? "alert" : "helpCircle"} size={17} />
        </div>
        <div className="min-w-0 flex-1">
          <p id={messageId} className="pt-1 text-sm font-medium leading-6 text-content whitespace-pre-wrap">
            {state.message}
          </p>
          {state.description && (
            <p id={descriptionId} className="mt-1.5 text-sm leading-5 text-muted">{state.description}</p>
          )}
        </div>
      </div>
      {state.items && state.items.length > 0 && (
        <div className="mx-5 mb-5 max-h-36 overflow-y-auto rounded border border-border bg-base px-3 py-2.5">
          {state.items.map((item) => (
            <div key={item} className="flex h-6 items-center gap-2 truncate font-mono text-xs text-content-2" title={item}>
              <Icon name="file" size={13} className="shrink-0 text-muted" />
              <span className="truncate">{item}</span>
            </div>
          ))}
        </div>
      )}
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
    </Modal>
  );
}
