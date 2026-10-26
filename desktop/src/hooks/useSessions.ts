import { useCallback, useEffect, useRef, useState } from "react";
import type { DaemonSessionSummary } from "@dtcloud/shared-ui/types/daemon";
import { tauriListSessions } from "../lib/tauri";

/**
 * 会话列表（M4 传输路径 ②）：shared 模式走 daemon `/api/sessions`（跨端
 * 同池可见），in_process 模式读本地 session_store——后端已把两模式映射为
 * 同构形状，本 hook 不分模式处理。
 */
export function useSessions() {
  const [sessions, setSessions] = useState<DaemonSessionSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await tauriListSessions();
      if (!mounted.current) return;
      setSessions(Array.isArray(res?.sessions) ? res.sessions : []);
    } catch (e) {
      if (!mounted.current) return;
      // `[daemon_off]` 前缀：shared 模式但 daemon 未运行（后端不隐式拉起）。
      const message = e instanceof Error ? e.message : String(e);
      setError(message);
      setSessions([]);
    } finally {
      if (mounted.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  return { sessions, loading, error, refresh };
}
