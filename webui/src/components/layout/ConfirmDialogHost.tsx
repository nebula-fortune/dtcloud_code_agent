import { ConfirmDialog } from "@dtcloud/shared-ui/components/ConfirmDialog";
import type { ConfirmState } from "@dtcloud/shared-ui/hooks/useConfirm";

interface Props {
  state: ConfirmState;
  onResult: (ok: boolean) => void;
}

/** 确认对话框挂载壳：ConfirmDialog + shared Modal 原语的懒加载入口。
 *  状态由 App 层 useConfirm 驱动，本组件只是渲染代理。 */
export function ConfirmDialogHost({ state, onResult }: Props) {
  return <ConfirmDialog state={state} onResult={onResult} />;
}
