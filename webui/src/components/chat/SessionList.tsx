import { useState, useEffect, useCallback } from "react";
import { fetchSessions } from "../../lib/api";
import type { SessionSummary } from "../../types";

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
 * Polls the structured `GET /api/sessions` summaries every 10s and re-fetches immediately when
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
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const relativeTime = (value: string) => {
    if (!value) return "刚刚创建";
    const timestamp = Date.parse(`${value.replace(" ", "T")}Z`);
    if (!Number.isFinite(timestamp)) return value;
    const seconds = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
    if (seconds < 60) return "刚刚更新";
    if (seconds < 3600) return `${Math.floor(seconds / 60)} 分钟前`;
    if (seconds < 86400) return `${Math.floor(seconds / 3600)} 小时前`;
    return `${Math.floor(seconds / 86400)} 天前`;
  };
  const statusLabel = (status: SessionSummary["status"]) =>
    status === "running" ? "运行中" : status === "idle" ? "可继续" : "已保存";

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
        {sessions.map((session) => {
          const isActive = session.id === currentSessionId;
          return (
            <button
              key={session.id}
              onClick={() => onSelect(session.id)}
              className={`session-row ${
                isActive
                  ? "bg-primary/20 text-content"
                  : "text-muted hover:bg-surface-2 hover:text-content"
              }`}
              title={`恢复点：${session.recoveryPoint || "尚无用户消息"}`}
            >
              <span className={`session-row-dot is-${session.status}`} />
              <span className="min-w-0 flex-1">
                <span className="flex min-w-0 items-center gap-2">
                  <span className="block min-w-0 flex-1 truncate text-xs font-medium">{session.taskSummary || "新会话"}</span>
                  <span className={`session-status is-${session.status}`}>{isActive ? `当前·${statusLabel(session.status)}` : statusLabel(session.status)}</span>
                </span>
                <span className="mt-0.5 flex min-w-0 items-center gap-1.5 text-[10px] text-content-4">
                  <span className="truncate font-mono">{session.model || "默认模型"}</span>
                  <span aria-hidden="true">·</span>
                  <span className="shrink-0">{relativeTime(session.updatedAt)}</span>
                </span>
                <span className="mt-1 block truncate text-[10px] text-content-3">
                  恢复点 {session.turnCount > 0 ? `#${session.turnCount}` : "-"} · {session.recoveryPoint || "尚未发送消息"}
                </span>
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
