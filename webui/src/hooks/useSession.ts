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
      } catch {
        if (!cancelled) setRetry((r) => r + 1); // re-run this effect → retry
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
    } catch (e) {
      console.error("Failed to create new session:", e);
    }
  }, []);

  return { sessionId, startNew };
}
