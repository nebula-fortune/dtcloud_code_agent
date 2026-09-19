import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { PendingTurnInfo } from "../../types/chat";
import { Icon } from "../Icons";
import { useToast } from "../Toast";

/**
 * 未完成 turn 的恢复提示条：会话载入时若检测到 pending 标记（进程
 * 中断/取消留下的），提示用户可注入与 REPL `/resume` 等价的恢复消息。
 */
export function PendingTurnBanner({
  pendingTurn,
  onResume,
}: {
  pendingTurn: PendingTurnInfo;
  onResume: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [resuming, setResuming] = useState(false);

  const handleResume = async () => {
    if (resuming) return;
    setResuming(true);
    try {
      await onResume();
    } catch (e) {
      // 恢复失败不能静默：用户点了按钮没反应也无从重试。
      toast(e instanceof Error ? e.message : t("chat.pendingTurn.resumeFailed"), "error");
    } finally {
      setResuming(false);
    }
  };

  return (
    <div
      className="pending-turn-banner flex items-center gap-2 border-b border-border-1 bg-surface-2 px-3 py-2 text-xs text-content-2"
      role="status"
      data-testid="pending-turn-banner"
    >
      <Icon name="alert" size={14} className="shrink-0 text-amber-500" />
      <span className="min-w-0 flex-1">
        {t("chat.pendingTurn.title")}
        {pendingTurn.input ? (
          <span className="ml-1 truncate text-content-3" title={pendingTurn.input}>
            {pendingTurn.input}
          </span>
        ) : null}
      </span>
      <button
        type="button"
        onClick={handleResume}
        disabled={resuming}
        className="shrink-0 rounded border border-border-1 px-2 py-1 text-content-1 transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand disabled:opacity-50"
      >
        {resuming ? t("chat.pendingTurn.resuming") : t("chat.pendingTurn.resume")}
      </button>
    </div>
  );
}
