import { useState, useEffect, useCallback } from "react";
import { newSession } from "../lib/api";

const STORAGE_KEY = "dtcode_session_id";

/**
 * Owns the current chat session id. On mount: reuse the id persisted in
 * localStorage (the server revives its history via get_or_create), or create a
 * new one. `startNew` creates a fresh session and persists it.
 */
export function useSession() {
  const [sessionId, setSessionId] = useState<string | null>(() =>
    localStorage.getItem(STORAGE_KEY)
  );
  // Bump to re-trigger the create effect after a failure (local server may
  // still be starting up); resets to 0 once a session is obtained.
  const [retry, setRetry] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (sessionId) return;
    let cancelled = false;
    // First attempt immediate; subsequent attempts back off 3s.
    const t = setTimeout(async () => {
      try {
        const id = await newSession();
        if (cancelled) return;
        localStorage.setItem(STORAGE_KEY, id);
        setSessionId(id);
        setError(null);
      } catch {
        if (!cancelled) { setError("无法连接到本地服务，正在重试…"); setRetry((r) => r + 1); }
      }
    }, retry === 0 ? 0 : 3000);
    return () => {
      cancelled = true;
      clearTimeout(t);
    };
  }, [sessionId, retry]);

  const startNew = useCallback(async () => {
    try {
      const id = await newSession();
      localStorage.setItem(STORAGE_KEY, id);
      setSessionId(id);
      setError(null);
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : "新建会话失败");
      return false;
    }
  }, []);

  const clearError = useCallback(() => setError(null), []);

  /// Switch to a specific existing session id (selected from the sidebar
  /// session picker). The server already has it in its SessionManager
  /// pool — we just persist the new id locally and re-key the ChatPanel
  /// (via App.tsx's `key={sessionId}`) so its in-memory state resets to
  /// the picked session's history.
  const setSession = useCallback((id: string) => {
    localStorage.setItem(STORAGE_KEY, id);
    setSessionId(id);
  }, []);

  return { sessionId, startNew, setSession, error, clearError };
}
