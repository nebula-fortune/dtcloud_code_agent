import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { useFocusTrap } from "@dtcloud/shared-ui/hooks/useFocusTrap";

interface Props {
  onClose: () => void;
}

/** 与 App.tsx 全局快捷键监听保持一致；新增快捷键时同步这里的行。 */
const ROWS: ReadonlyArray<{ labelKey: string; keys: string }> = [
  { labelKey: "commands.newSession", keys: "Ctrl+N" },
  { labelKey: "commands.toggleSidebar", keys: "Ctrl+B" },
  { labelKey: "commands.title", keys: "Ctrl+P / Ctrl+K" },
  { labelKey: "commands.toggleTheme", keys: "Ctrl+T" },
  { labelKey: "shortcuts.closeOrCollapse", keys: "Esc" },
];

/** 键盘快捷键说明对话框（从命令面板的「键盘快捷键」条目打开）。 */
export function ShortcutsDialog({ onClose }: Props) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef, { onEscape: onClose });

  return (
    <div
      className="overlay-enter fixed inset-0 z-modal flex items-center justify-center bg-black/60 px-4 backdrop-blur-[1px]"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="shortcuts-dialog-title"
        className="w-full max-w-sm overflow-hidden rounded-md border border-border-2 bg-surface shadow-md"
      >
        <div className="flex h-11 items-center justify-between border-b border-border-1 px-4">
          <h2 id="shortcuts-dialog-title" className="text-sm font-semibold text-content-1">
            {t("shortcuts.title")}
          </h2>
          <button
            type="button"
            autoFocus
            onClick={onClose}
            className="grid h-7 w-7 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content-1"
            aria-label={t("common.close")}
          >
            <Icon name="close" size={14} />
          </button>
        </div>
        <ul className="max-h-80 overflow-y-auto px-4 py-3">
          {ROWS.map((row) => (
            <li key={row.labelKey} className="flex h-9 items-center justify-between gap-4 text-sm">
              <span className="text-content-2">{t(row.labelKey)}</span>
              <kbd className="shrink-0 rounded border border-border-1 bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-content-3">
                {row.keys}
              </kbd>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
