import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { useFocusTrap } from "@dtcloud/shared-ui/hooks/useFocusTrap";

interface Props {
  onClose: () => void;
}

/** 与 App.tsx 全局快捷键监听及 CodeEditor/GitPanel 内快捷键保持一致；新增时同步这里的行。 */
const ROWS: ReadonlyArray<{ labelKey: string; keys: string }> = [
  { labelKey: "commandPalette.jumpToFile", keys: "Ctrl+P" },
  { labelKey: "commandPalette.commandPalette", keys: "Ctrl+Shift+P" },
  { labelKey: "shortcuts.toggleSidebar", keys: "Ctrl+B" },
  { labelKey: "shortcuts.toggleBottomPanel", keys: "Ctrl+J" },
  { labelKey: "shortcuts.closeTab", keys: "Ctrl+W" },
  { labelKey: "commandPalette.save", keys: "Ctrl+S" },
  { labelKey: "shortcuts.gitCommit", keys: "Ctrl+Enter" },
];

/** 键盘快捷键说明对话框（从命令面板的「键盘快捷键」条目打开）。 */
export function ShortcutsDialog({ onClose }: Props) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef, { onEscape: onClose });

  return (
    <div
      className="fixed inset-0 z-[200] flex items-center justify-center bg-black/60 px-4 backdrop-blur-[1px]"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="shortcuts-dialog-title"
        className="w-full max-w-sm overflow-hidden rounded-md border border-border-light bg-surface"
        style={{ boxShadow: "var(--shadow-md)" }}
      >
        <div className="flex h-11 items-center justify-between border-b border-border px-4">
          <h2 id="shortcuts-dialog-title" className="text-sm font-semibold text-content">
            {t("shortcuts.title")}
          </h2>
          <button
            type="button"
            autoFocus
            onClick={onClose}
            className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
            aria-label={t("common.close")}
          >
            <Icon name="close" size={14} />
          </button>
        </div>
        <ul className="max-h-80 overflow-y-auto px-4 py-3">
          {ROWS.map((row) => (
            <li key={row.labelKey} className="flex h-9 items-center justify-between gap-4 text-sm">
              <span className="text-content-2">{t(row.labelKey)}</span>
              <kbd className="shrink-0 rounded border border-border bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-muted">
                {row.keys}
              </kbd>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
