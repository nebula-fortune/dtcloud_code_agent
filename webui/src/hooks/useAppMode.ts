import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import { fetchMode, setMode as persistMode } from "../lib/api";
import type { AppMode } from "../types";

/** 会话模式（build/plan）：随 sessionId 拉取，切换时持久化到服务端。 */
export function useAppMode(sessionId: string | null) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [mode, setMode] = useState<AppMode>("build");
  const [modeBusy, setModeBusy] = useState(false);

  useEffect(() => {
    if (!sessionId) return;
    let cancelled = false;
    fetchMode(sessionId)
      .then((m) => {
        if (!cancelled) setMode(m);
      })
      .catch(() => {
        // 拉取失败保留当前 mode（不重置界面状态），并提示显示可能与服务端不一致。
        if (!cancelled) toast(t("app.modeFetchError"), "error");
      });
    return () => {
      cancelled = true;
    };
  }, [sessionId, t, toast]);

  const handleModeChange = useCallback(
    async (next: AppMode) => {
      if (!sessionId || next === mode || modeBusy) return;
      setModeBusy(true);
      try {
        setMode(await persistMode(sessionId, next));
      } catch (error) {
        toast(error instanceof Error ? error.message : t("app.modeError"), "error");
      } finally {
        setModeBusy(false);
      }
    },
    [sessionId, mode, modeBusy, t, toast],
  );

  return { mode, modeBusy, handleModeChange };
}
