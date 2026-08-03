import { useState, useEffect, useCallback } from "react";
import { fetchMode, newSession } from "../lib/api";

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
  const [connectionState, setConnectionState] = useState<"connecting" | "connected" | "offline">(
    "connecting"
  );

  useEffect(() => {
    let cancelled = false;
    if (sessionId) {
      setConnectionState("connecting");
      void fetchMode(sessionId)
        .then(() => {
          if (!cancelled) {
            setError(null);
            setConnectionState("connected");
          }
        })
        .catch(() => {
          if (!cancelled) {
            localStorage.removeItem(STORAGE_KEY);
            setSessionId(null);
            setError("无法连接本地服务");
            setConnectionState("offline");
          }
        });
      return () => { cancelled = true; };
    }
    // 首次立即连接，失败后逐步退避，避免错误提示反复闪烁。
    setConnectionState(retry === 0 ? "connecting" : "offline");
    const delay = retry === 0 ? 0 : Math.min(3000 * 2 ** Math.min(retry - 1, 3), 30000);
    const t = setTimeout(async () => {
      try {
        const id = await newSession();
        if (cancelled) return;
        localStorage.setItem(STORAGE_KEY, id);
        setSessionId(id);
        setError(null);
        setConnectionState("connected");
      } catch {
        if (!cancelled) {
          setError("无法连接本地服务");
          setConnectionState("offline");
          setRetry((r) => r + 1);
        }
      }
    }, delay);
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
      setConnectionState("connected");
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : "新建会话失败");
      setConnectionState("offline");
      return false;
    }
  }, []);

  const retryNow = useCallback(() => {
    setError(null);
    setConnectionState("connecting");
    setRetry(0);
  }, []);

  /// Switch to a specific existing session id (selected from the sidebar
  /// session picker). The server already has it in its SessionManager
  /// pool — we just persist the new id locally and re-key the ChatPanel
  /// (via App.tsx's `key={sessionId}`) so its in-memory state resets to
  /// the picked session's history.
  const setSession = useCallback((id: string) => {
    localStorage.setItem(STORAGE_KEY, id);
    setConnectionState("connecting");
    setSessionId(id);
  }, []);

  return { sessionId, startNew, setSession, error, connectionState, retryNow };
}
