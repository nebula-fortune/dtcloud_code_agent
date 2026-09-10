import { useCallback, useState } from "react";

export interface ConfirmOptions {
  /** 标题或主文案（必填） */
  message: string;
  /** 可选补充说明（如影响范围），渲染在 message 下方 */
  description?: string;
  /** 可选明细列表（如受影响文件），滚动展示 */
  items?: string[];
  /** 取消按钮文字，默认 common.cancel */
  cancelText?: string;
  /** 确认按钮文字，默认 common.confirm */
  confirmText?: string;
  /** 确认按钮是否危险样式（红色） */
  danger?: boolean;
}

export interface ConfirmState extends ConfirmOptions {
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
 * 自定义确认对话框 Hook（desktop/webui 共用），替代浏览器原生 window.confirm。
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
      setState((prev) => {
        // 关键：覆盖前先把上一次未结算的 confirm 以 false（取消）结算掉，
        // 否则上一次 await 会永久挂起（promise 永不 settle），调用方逻辑卡死。
        prev.resolve?.(false);
        return { ...options, open: true, resolve };
      });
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
