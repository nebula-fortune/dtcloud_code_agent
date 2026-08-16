import { useRef } from "react";
import { Icon } from "./Icons";
import { useFocusTrap } from "../hooks/useFocusTrap";

export interface ShortcutRow {
  /** 稳定 key（建议用 i18n labelKey）。 */
  id: string;
  /** 已翻译的动作描述。 */
  label: string;
  /** 按键显示（如 "Ctrl+P"，不翻译）。 */
  keys: string;
}

export interface ShortcutsDialogShellProps {
  onClose: () => void;
  /** 对话框标题（已翻译）。 */
  title: string;
  /** 关闭按钮 aria-label（已翻译）。 */
  closeLabel: string;
  /** 快捷键行；label 由端内翻译后传入（各端快捷键集合与命名空间不同）。 */
  rows: ReadonlyArray<ShortcutRow>;
}

/**
 * 键盘快捷键说明对话框外壳：遮罩（点击关闭）+ 焦点陷阱（Esc 关闭）+
 * 标题栏 + 关闭按钮 + 滚动行列表。两端共用——此前各自手写同一外壳，
 * desktop 侧已漂移（z-sticky 而非 z-modal、缺 overlay-enter 进场动画）。
 * 快捷键数据（ROWS）留在各端，与各自的全局监听保持一致。
 */
export function ShortcutsDialogShell({ onClose, title, closeLabel, rows }: ShortcutsDialogShellProps) {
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
            {title}
          </h2>
          <button
            type="button"
            autoFocus
            onClick={onClose}
            className="grid h-7 w-7 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content-1"
            aria-label={closeLabel}
          >
            <Icon name="close" size={14} />
          </button>
        </div>
        <ul className="max-h-80 overflow-y-auto px-4 py-3">
          {rows.map((row) => (
            <li key={row.id} className="flex h-9 items-center justify-between gap-4 text-sm">
              <span className="text-content-2">{row.label}</span>
              <kbd className="shrink-0 rounded border border-border-1 bg-surface-2 px-1.5 py-0.5 font-mono text-xs text-content-3">
                {row.keys}
              </kbd>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
