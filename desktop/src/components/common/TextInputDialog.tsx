import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

interface TextInputDialogProps {
  title: string;
  label: string;
  initialValue?: string;
  submitLabel: string;
  validate?: (value: string) => string | null;
  onSubmit: (value: string) => Promise<void> | void;
  onCancel: () => void;
}

export function TextInputDialog({
  title,
  label,
  initialValue = "",
  submitLabel,
  validate,
  onSubmit,
  onCancel,
}: TextInputDialogProps) {
  const { t } = useTranslation();
  const [value, setValue] = useState(initialValue);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const busyRef = useRef(busy);
  const onCancelRef = useRef(onCancel);
  const previousFocusRef = useRef<HTMLElement | null>(
    typeof document === "undefined" ? null : document.activeElement as HTMLElement | null,
  );
  const titleId = useId();
  const inputId = useId();
  const errorId = useId();
  busyRef.current = busy;
  onCancelRef.current = onCancel;

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
    const previousFocus = previousFocusRef.current;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busyRef.current) {
        event.preventDefault();
        onCancelRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const focusable = dialogRef.current?.querySelectorAll<HTMLElement>("input:not(:disabled), button:not(:disabled)");
      if (!focusable?.length) return;
      const first = focusable[0]!;
      const last = focusable[focusable.length - 1]!;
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

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const nextError = validate?.(value) ?? null;
    setError(nextError);
    if (nextError) return;
    setBusy(true);
    try {
      await onSubmit(value.trim());
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-[200] flex items-center justify-center bg-black/60 px-4 backdrop-blur-[1px]" role="presentation">
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="w-full max-w-sm overflow-hidden rounded-md border border-border-light bg-surface"
        style={{ boxShadow: "var(--shadow-md)" }}
      >
        <form onSubmit={handleSubmit}>
          <div className="p-5">
            <div className="mb-4 flex items-center gap-3">
              <div className="grid h-8 w-8 shrink-0 place-items-center rounded-md bg-primary-light text-primary">
                <Icon name="file" size={16} />
              </div>
              <h2 id={titleId} className="text-sm font-semibold text-content">{title}</h2>
            </div>
            <label htmlFor={inputId} className="mb-1.5 block text-xs font-medium text-content-2">{label}</label>
            <input
              ref={inputRef}
              id={inputId}
              value={value}
              disabled={busy}
              aria-invalid={!!error}
              aria-describedby={error ? errorId : undefined}
              onChange={(event) => {
                const next = event.target.value;
                setValue(next);
                if (error) setError(validate?.(next) ?? null);
              }}
              className="h-9 w-full rounded border border-border bg-base px-3 text-sm text-content outline-none focus:border-primary disabled:opacity-60"
            />
            {error && <p id={errorId} role="alert" className="mt-2 text-xs text-danger">{error}</p>}
          </div>
          <div className="flex justify-end gap-2 border-t border-border bg-base/40 px-4 py-3">
            <button type="button" disabled={busy} onClick={onCancel} className="h-8 rounded border border-border px-3 text-xs font-medium text-content-2 hover:bg-surface-2 disabled:opacity-50">
              {t("common.cancel")}
            </button>
            <button type="submit" disabled={busy || !value.trim()} className="flex h-8 min-w-16 items-center justify-center gap-2 rounded bg-primary px-3 text-xs font-semibold text-white disabled:opacity-50">
              {busy && <Icon name="loading" size={13} className="animate-spin" />}
              {submitLabel}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
