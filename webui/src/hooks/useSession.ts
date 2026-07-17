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

  useEffect(() => {
    if (sessionId) return;
    let cancelled = false;
    (async () => {
      try {
        const id = await newSession();
        if (cancelled) return;
        localStorage.setItem(STORAGE_KEY, id);
        setSessionId(id);
      } catch {
        // If the initial create fails, sessionId stays null until a page reload
        // (no auto-retry). The UI renders a waiting state in the meantime.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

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
