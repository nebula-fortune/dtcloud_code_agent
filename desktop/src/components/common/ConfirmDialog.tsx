import { useCallback, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

interface ConfirmOptions {
  /** 标题或主文案（必填） */
  message: string;
  /** 取消按钮文字，默认 common.cancel */
  cancelText?: string;
  /** 确认按钮文字，默认 common.confirm */
  confirmText?: string;
  /** 确认按钮是否危险样式（红色） */
  danger?: boolean;
}

interface ConfirmState extends ConfirmOptions {
  open: boolean;
  resolve?: (value: boolean) => void;
}

export interface UseConfirmReturn {
  /** 调用以弹出确认框，返回 Promise<boolean>（true=确认, false=取消） */
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  /** 当前确认框状态（驱动渲染） */
  state: ConfirmState;
  /** 内部：用户点了确认/取消 */
  handleResult: (ok: boolean) => void;
}

/**
 * 自定义确认对话框 Hook，替代浏览器原生 window.confirm。
 *
 * 用法：
 *   const { confirm, state, handleResult } = useConfirm();
 *   if (!await confirm({ message: "确定删除？", danger: true })) return;
 *   // 在组件 JSX 末尾渲染：
 *   <ConfirmDialog state={state} onResult={handleResult} />
 */
export function useConfirm(): UseConfirmReturn {
  const [state, setState] = useState<ConfirmState>({ open: false, message: "" });

  const confirm = useCallback((options: ConfirmOptions): Promise<boolean> => {
    return new Promise<boolean>((resolve) => {
      setState({ ...options, open: true, resolve });
    });
  }, []);

  const handleResult = useCallback((ok: boolean) => {
    setState((prev) => {
      prev.resolve?.(ok);
      return { ...prev, open: false, resolve: undefined };
    });
  }, []);

  return { confirm, state, handleResult };
}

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
