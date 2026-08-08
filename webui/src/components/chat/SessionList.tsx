import { useState, useEffect, useCallback } from "react";
import { fetchSessions } from "../../lib/api";

interface Props {
  currentSessionId: string;
  onSelect: (sessionId: string) => void;
  onNewSession: () => void;
  /** Caller pushes a counter when a new session is created so the list
   *  refetches without us wiring events into the parent. */
  refreshKey?: number;
}

/**
 * Live session list for the webui sidebar.
 *
 * Polls `GET /api/sessions` every 10s and re-fetches immediately when
 * the `refreshKey` prop changes (parent bumps it after a `new_session`
 * call). The polling interval is coarse because the sidebar is
 * informational — a stale-by-10-seconds list is fine, and we don't
 * want to hammer the server every time a chat bubble renders.
 *
 * Click a row to switch the active session; the parent re-mounts
 * `ChatPanel` (via the `key={sessionId}` in `App.tsx`) so the in-memory
 * useChat state resets cleanly to the new session's history.
 */
export function SessionList({ currentSessionId, onSelect, onNewSession, refreshKey = 0 }: Props) {
  const [sessions, setSessions] = useState<string[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sessionLabel = (sid: string, index: number) => {
    const suffix = sid.replace(/[^a-zA-Z0-9]/g, "").slice(-6).toUpperCase();
    return `会话 ${sessions.length - index}${suffix ? ` · ${suffix}` : ""}`;
  };

  const reload = useCallback(async () => {
    setIsLoading(true);
    try {
      const list = await fetchSessions();
      setSessions(list);
      setError(null);
    } catch {
      setError("会话列表加载失败");
    } finally {
      setIsLoading(false);
    }
  }, []);

  useEffect(() => {
    reload();
    // Pause polling while the tab is hidden (background/minimized) and
    // re-fetch immediately when it becomes visible again.
    const t = setInterval(() => {
      if (!document.hidden) void reload();
    }, 10_000);
    const onVisibilityChange = () => {
      if (!document.hidden) void reload();
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [reload, refreshKey]);

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-2 px-3 py-2 border-b border-border">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted flex-1">
          会话 ({sessions.length})
        </span>
        <button
          onClick={onNewSession}
          className="text-xs px-2 py-0.5 rounded border border-border text-muted hover:text-content hover:border-primary transition-colors"
          title="新建会话"
        >
          + 新建
        </button>
      </div>
      <div className="flex-1 overflow-y-auto">
        {isLoading && sessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">加载中…</div>
        )}
        {!isLoading && sessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">
            {error ? <><span className="text-danger">{error}</span><button className="ml-2 text-content-2 underline" onClick={reload}>重试</button></> : "暂无活跃会话"}
          </div>
        )}
        {sessions.map((sid, index) => {
          const isActive = sid === currentSessionId;
          return (
            <button
              key={sid}
              onClick={() => onSelect(sid)}
              className={`session-row ${
                isActive
                  ? "bg-primary/20 text-content"
                  : "text-muted hover:bg-surface-2 hover:text-content"
              }`}
              title={sid}
            >
              <span className="session-row-dot" />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-xs font-medium">{sessionLabel(sid, index)}</span>
                <span className="block truncate text-[10px] font-mono text-content-4">{isActive ? "当前会话" : "点击切换"}</span>
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
