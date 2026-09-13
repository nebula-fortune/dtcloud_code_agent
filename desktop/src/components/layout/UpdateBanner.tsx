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

/** 自更新提示横幅：发现新版本时显示在底部状态栏上方。 */
export function UpdateBanner({ updateInfo, downloadProgress, dismissed, onApply, onDismiss }: UpdateBannerProps) {
  const { t } = useTranslation();
  if (!updateInfo?.available || dismissed) return null;

  return (
    <div
      className="fixed bottom-8 left-1/2 z-50 flex min-w-[360px] -translate-x-1/2 items-center gap-3 rounded-md border px-4 py-2.5"
      style={{
        background: "var(--color-surface-2)",
        borderColor: "var(--color-primary)",
        boxShadow: "var(--shadow-md)",
      }}
    >
      <span className="text-sm">
        {t("app.updateFound", { version: updateInfo.version })}
      </span>
      {downloadProgress ? (
        <div className="flex items-center gap-2 min-w-[140px]">
          <div
            className="flex-1 h-1.5 bg-surface-3 rounded overflow-hidden"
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
          className="text-muted hover:text-content text-xs"
          aria-label={t("app.updateLater")}
        >
          <Icon name="close" size={14} />
        </button>
      </Tooltip>
    </div>
  );
}
