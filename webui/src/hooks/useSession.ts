import { useState, useEffect, useCallback, useRef } from "react";
import { fetchMode, newSession } from "../lib/api";
import i18n from "../i18n";
import { recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";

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
    if (retry > 0) {
      recordPerformanceMetric("session.reconnect_attempt", retry, { surface: "webui" }, "count");
    }
    // 首次立即连接，失败后逐步退避，避免错误提示反复闪烁。
    // 两条路径（探测已有会话 / 创建新会话）共用同一套退避重试。
    setConnectionState(retry === 0 ? "connecting" : "offline");
    const delay = retry === 0 ? 0 : Math.min(3000 * 2 ** Math.min(retry - 1, 3), 30000);
    const t = setTimeout(async () => {
      if (sessionId) {
        // 复用持久化的会话 id：先探测服务端是否仍然可达/认可该 id。
        try {
          await fetchMode(sessionId);
          if (cancelled) return;
          setError(null);
          setConnectionState("connected");
          setRetry(0);
        } catch (e) {
          if (cancelled) return;
          if ((e as { status?: number }).status === 404) {
            // 404：会话在服务端确实已失效 → 清掉缓存，走下方新会话流程。
            localStorage.removeItem(STORAGE_KEY);
            setSessionId(null);
          } else {
            // 网络错误/5xx/超时：多半只是服务暂未就绪 → 保留 sessionId
            // 退避重试；绝不能新建会话，否则旧会话在 UI 上"丢失"。
            setError(i18n.t("runtime.connectFailed"));
            setConnectionState("offline");
            setRetry((r) => r + 1);
          }
        }
        return;
      }
      try {
        const id = await newSession();
        if (cancelled) return;
        localStorage.setItem(STORAGE_KEY, id);
        setSessionId(id);
        setError(null);
        setConnectionState("connected");
        setRetry(0);
      } catch {
        if (!cancelled) {
          setError(i18n.t("runtime.connectFailed"));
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

  // in-flight 守卫：快速连点/快捷键连按时只保留第一次请求，避免产生无人
  // 引用的孤儿会话（第二次及以后的调用直接返回 false）。
  const startingRef = useRef(false);

  const startNew = useCallback(async () => {
    if (startingRef.current) return false;
    startingRef.current = true;
    try {
      const id = await newSession();
      localStorage.setItem(STORAGE_KEY, id);
      setSessionId(id);
      setError(null);
      setConnectionState("connected");
      setRetry(0);
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : i18n.t("runtime.newSessionFailed"));
      setConnectionState("offline");
      return false;
    } finally {
      startingRef.current = false;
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
