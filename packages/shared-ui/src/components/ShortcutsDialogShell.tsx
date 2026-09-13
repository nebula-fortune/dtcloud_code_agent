import { Icon } from "./Icons";
import { Modal } from "./overlay/Modal";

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
 * 键盘快捷键说明对话框外壳：骨架走 Modal 原语（遮罩点击关闭、焦点陷阱、
 * Esc、z-modal、统一进场动画——替代此前各端手写的 overlay-enter）。
 * 快捷键数据（ROWS）留在各端，与各自的全局监听保持一致。
 * 由父组件条件渲染挂载，关闭即卸载（不播退场动画）。
 */
export function ShortcutsDialogShell({ onClose, title, closeLabel, rows }: ShortcutsDialogShellProps) {
  return (
    <Modal
      open
      onClose={onClose}
      labelledBy="shortcuts-dialog-title"
      size="sm"
      className="rounded-md border border-border-2 bg-surface shadow-md"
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
    </Modal>
  );
}
