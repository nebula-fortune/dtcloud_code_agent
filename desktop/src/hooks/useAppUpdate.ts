import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { checkForUpdate, downloadAndInstallUpdate, type UpdateInfo, type UpdateProgress } from "../lib/tauri";
import { formatError } from "../lib/utils";
import { useToast } from "../components/common/useToast";

const UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
const UPDATE_CHECK_STORAGE_KEY = "dtcloud-last-update-check";
const UPDATE_CHECK_DELAY_MS = 3000;
const UPDATE_RETRY_DELAYS_MS = [30_000, 2 * 60_000, 5 * 60_000] as const;

export function useAppUpdate() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [downloadProgress, setDownloadProgress] = useState<UpdateProgress | null>(null);
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    let retryIndex = 0;

    const schedule = (delay: number) => {
      timer = window.setTimeout(check, delay);
    };

    const check = async () => {
      try {
        const last = Number(localStorage.getItem(UPDATE_CHECK_STORAGE_KEY) ?? 0);
        if (Number.isFinite(last) && last > 0 && Date.now() - last < UPDATE_CHECK_INTERVAL_MS) return;
      } catch {
        // 隐私模式下仍执行检查，仅跳过节流持久化。
      }

      try {
        const info = await checkForUpdate();
        if (cancelled || info === null) return;
        try {
          localStorage.setItem(UPDATE_CHECK_STORAGE_KEY, String(Date.now()));
        } catch {
          // 检查结果仍然有效，仅无法持久化节流状态。
        }
        if (info.available) setUpdateInfo(info);
      } catch {
        if (cancelled) return;
        const retryDelay = UPDATE_RETRY_DELAYS_MS[retryIndex];
        retryIndex += 1;
        if (retryDelay !== undefined) schedule(retryDelay);
      }
    };

    schedule(UPDATE_CHECK_DELAY_MS);
    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, []);

  const applyUpdate = useCallback(async () => {
    setDownloadProgress({ downloaded: 0, contentLength: 0, ratio: 0 });
    try {
      const version = await downloadAndInstallUpdate(setDownloadProgress);
      if (version) {
        setUpdateInfo(null);
        setDismissed(true);
      }
    } catch (e) {
      toast(t("app.updateFailed", { error: formatError(e, t("error.operationFailed")) }), "error");
    } finally {
      setDownloadProgress(null);
    }
  }, [t, toast]);

  return {
    updateInfo,
    downloadProgress,
    dismissed,
    dismiss: () => setDismissed(true),
    applyUpdate,
  };
}
