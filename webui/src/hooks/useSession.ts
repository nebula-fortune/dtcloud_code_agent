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
        // leave null; UI stays in a waiting state — a retry happens on next interaction
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

  const startNew = useCallback(async () => {
    const id = await newSession();
    localStorage.setItem(STORAGE_KEY, id);
    setSessionId(id);
  }, []);

  return { sessionId, startNew };
}
