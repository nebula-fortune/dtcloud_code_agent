import { useCallback, useEffect, useState } from "react";
import { checkForUpdate, downloadAndInstallUpdate, type UpdateInfo, type UpdateProgress } from "../lib/tauri";

const UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
const UPDATE_CHECK_STORAGE_KEY = "dtcloud-last-update-check";
const UPDATE_CHECK_DELAY_MS = 3000;

export function useAppUpdate() {
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [downloadProgress, setDownloadProgress] = useState<UpdateProgress | null>(null);
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const check = async () => {
      try {
        const last = Number(localStorage.getItem(UPDATE_CHECK_STORAGE_KEY) ?? 0);
        if (Number.isFinite(last) && last > 0 && Date.now() - last < UPDATE_CHECK_INTERVAL_MS) return;
        localStorage.setItem(UPDATE_CHECK_STORAGE_KEY, String(Date.now()));
      } catch {
        // 隐私模式下仍执行检查，仅跳过节流持久化。
      }
      const info = await checkForUpdate();
      if (!cancelled && info?.available) setUpdateInfo(info);
    };
    const timer = window.setTimeout(check, UPDATE_CHECK_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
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
    } finally {
      setDownloadProgress(null);
    }
  }, []);

  return {
    updateInfo,
    downloadProgress,
    dismissed,
    dismiss: () => setDismissed(true),
    applyUpdate,
  };
}
