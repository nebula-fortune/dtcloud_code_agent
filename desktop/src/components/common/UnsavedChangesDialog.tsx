import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Modal } from "@dtcloud/shared-ui/components/overlay/Modal";

export type UnsavedChangesResult = "save" | "discard" | "cancel";

interface Props {
  fileName: string;
  saving?: boolean;
  onResult: (result: UnsavedChangesResult) => void;
}

/**
 * 关闭未保存文件时提供保存、不保存和取消三个明确出口。
 * 遮罩/Esc/焦点陷阱走 shared Modal 原语；Esc 与遮罩点击都视为取消，
 * 保存进行中（saving）忽略关闭，避免重复提交。
 */
export function UnsavedChangesDialog({ fileName, saving = false, onResult }: Props) {
  const { t } = useTranslation();
  const onResultRef = useRef(onResult);
  const savingRef = useRef(saving);
  onResultRef.current = onResult;
  savingRef.current = saving;

  return (
    <Modal
      open
      onClose={() => {
        if (!savingRef.current) onResultRef.current("cancel");
      }}
      labelledBy="unsaved-dialog-title"
      describedBy="unsaved-dialog-description"
      size="md"
      className="rounded-md border border-border-light bg-surface shadow-md"
    >
      <div className="flex gap-3 p-5">
        <div className="grid h-8 w-8 shrink-0 place-items-center rounded-md bg-warning/10 text-warning">
          <Icon name="save" size={16} />
        </div>
        <div className="min-w-0 flex-1">
          <h2 id="unsaved-dialog-title" className="text-sm font-semibold text-content">
            {t("app.unsaved.title")}
          </h2>
          <p id="unsaved-dialog-description" className="mt-1.5 text-sm leading-5 text-muted">
            {t("app.unsaved.description", { name: fileName })}
          </p>
        </div>
      </div>
      <div className="flex flex-wrap justify-end gap-2 border-t border-border bg-base/40 px-4 py-3">
        <button type="button" disabled={saving} onClick={() => onResult("cancel")}
          className="h-8 rounded border border-border px-3 text-xs font-medium text-content-2 hover:bg-surface-2 hover:text-content disabled:opacity-50">
          {t("common.cancel")}
        </button>
        <button type="button" disabled={saving} onClick={() => onResult("discard")}
          className="h-8 rounded px-3 text-xs font-medium text-danger hover:bg-danger/10 disabled:opacity-50">
          {t("app.unsaved.discard")}
        </button>
        <button type="button" autoFocus disabled={saving} onClick={() => onResult("save")}
          aria-busy={saving}
          className="flex h-8 min-w-20 items-center justify-center gap-2 rounded bg-primary px-3 text-xs font-semibold text-white hover:brightness-110 disabled:opacity-60">
          {saving && <Icon name="loading" size={13} className="animate-spin" />}
          {saving ? t("app.unsaved.saving") : t("common.save")}
        </button>
      </div>
    </Modal>
  );
}
