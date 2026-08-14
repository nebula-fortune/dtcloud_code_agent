import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

interface ConfirmActionDialogProps {
  title: string;
  description: string;
  items: string[];
  confirmLabel: string;
  busy?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

export function ConfirmActionDialog({
  title,
  description,
  items,
  confirmLabel,
  busy = false,
  onConfirm,
  onCancel,
}: ConfirmActionDialogProps) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDivElement>(null);
  const cancelRef = useRef(onCancel);
  const busyRef = useRef(busy);
  cancelRef.current = onCancel;
  busyRef.current = busy;

  useEffect(() => {
    const previousFocus = document.activeElement as HTMLElement | null;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busyRef.current) {
        event.preventDefault();
        cancelRef.current();
      }
      if (event.key !== "Tab") return;
      const buttons = dialogRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
      if (!buttons?.length) return;
      const first = buttons[0]!;
      const last = buttons[buttons.length - 1]!;
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      previousFocus?.focus();
    };
  }, []);

  return (
    <div className="fixed inset-0 z-[200] flex items-center justify-center bg-black/60 px-4 backdrop-blur-[1px]" role="presentation">
      <div
        ref={dialogRef}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="confirm-action-title"
        aria-describedby="confirm-action-description"
        className="w-full max-w-md overflow-hidden rounded-md border border-border-light bg-surface"
        style={{ boxShadow: "var(--shadow-md)" }}
      >
        <div className="flex gap-3 p-5 pb-4">
          <div className="grid h-8 w-8 shrink-0 place-items-center rounded-md bg-danger/10 text-danger">
            <Icon name="alert" size={17} />
          </div>
          <div className="min-w-0 flex-1">
            <h2 id="confirm-action-title" className="text-sm font-semibold text-content">{title}</h2>
            <p id="confirm-action-description" className="mt-1.5 text-sm leading-5 text-muted">{description}</p>
          </div>
        </div>
        <div className="mx-5 mb-5 max-h-36 overflow-y-auto rounded border border-border bg-base px-3 py-2.5">
            {items.map((item) => (
              <div key={item} className="flex h-6 items-center gap-2 truncate font-mono text-xs text-content-2" title={item}>
                <Icon name="file" size={13} className="shrink-0 text-muted" />
                <span className="truncate">{item}</span>
              </div>
            ))}
        </div>
        <div className="flex justify-end gap-2 border-t border-border bg-base/40 px-4 py-3">
          <button
            type="button"
            autoFocus
            disabled={busy}
            onClick={onCancel}
            className="h-8 rounded border border-border px-3 text-xs font-medium text-content-2 hover:bg-surface-2 hover:text-content disabled:opacity-50"
          >
            {t("common.cancel")}
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={onConfirm}
            aria-busy={busy}
            className="flex h-8 items-center gap-2 rounded bg-danger px-3 text-xs font-semibold text-white hover:brightness-110 disabled:opacity-50"
          >
            {busy && <Icon name="loading" size={13} className="animate-spin" />}
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
