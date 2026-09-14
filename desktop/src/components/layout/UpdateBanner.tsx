import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import type { UpdateInfo, UpdateProgress } from "../../lib/tauri";

interface UpdateBannerProps {
  updateInfo: UpdateInfo | null;
  downloadProgress: UpdateProgress | null;
  dismissed: boolean;
  onApply: () => void;
  onDismiss: () => void;
}

/** 自更新提示条：发现新版本时显示在底部状态栏上方（文档流内 push，非悬浮——
 *  不遮挡底部面板的终端输入行/diff tab 栏）。 */
export function UpdateBanner({ updateInfo, downloadProgress, dismissed, onApply, onDismiss }: UpdateBannerProps) {
  const { t } = useTranslation();
  if (!updateInfo?.available || dismissed) return null;

  return (
    <div
      className="flex shrink-0 items-center gap-3 border-t px-4 py-2"
      style={{
        background: "var(--color-surface-2)",
        borderColor: "var(--color-primary)",
      }}
    >
      <span className="text-sm">
        {t("app.updateFound", { version: updateInfo.version })}
      </span>
      {downloadProgress ? (
        <div className="flex items-center gap-2 min-w-[140px] flex-1">
          <div
            className="max-w-[240px] flex-1 h-1.5 bg-surface-3 rounded overflow-hidden"
            role="progressbar"
            aria-valuenow={Math.round(downloadProgress.ratio * 100)}
            aria-valuemin={0}
            aria-valuemax={100}
          >
            <div
              className="h-full bg-primary transition-all"
              style={{ width: `${Math.round(downloadProgress.ratio * 100)}%` }}
            />
          </div>
          <span className="text-xs text-muted">
            {Math.round(downloadProgress.ratio * 100)}%
          </span>
        </div>
      ) : (
        <button
          onClick={onApply}
          className="px-3 py-1 text-xs rounded bg-primary text-white hover:opacity-90"
        >
          {t("app.updateNow")}
        </button>
      )}
      <Tooltip content={t("app.updateLater")} side="top">
        <button
          onClick={onDismiss}
          className="ml-auto text-muted hover:text-content text-xs"
          aria-label={t("app.updateLater")}
        >
          <Icon name="close" size={14} />
        </button>
      </Tooltip>
    </div>
  );
}
