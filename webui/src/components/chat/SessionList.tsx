import { useState, useEffect, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { ConfirmDialog } from "@dtcloud/shared-ui/components/ConfirmDialog";
import { useConfirm } from "@dtcloud/shared-ui/hooks/useConfirm";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import { fetchSessions, deleteSession } from "../../lib/api";
import type { SessionSummary } from "../../types";

interface Props {
  currentSessionId: string;
  onSelect: (sessionId: string) => void;
  onNewSession: () => void;
  /** Caller pushes a counter when a new session is created so the list
   *  refetches without us wiring events into the parent. */
  refreshKey?: number;
  /** 当前会话被删除后的兜底：由父级新建/切换会话。 */
  onCurrentSessionDeleted: () => void;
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
export function SessionList({ currentSessionId, onSelect, onNewSession, refreshKey = 0, onCurrentSessionDeleted }: Props) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const relativeTime = (value: string) => {
    if (!value) return t("sessions.justCreated");
    const timestamp = Date.parse(`${value.replace(" ", "T")}Z`);
    if (!Number.isFinite(timestamp)) return value;
    const seconds = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
    if (seconds < 60) return t("sessions.justUpdated");
    if (seconds < 3600) return t("sessions.minutesAgo", { count: Math.floor(seconds / 60) });
    if (seconds < 86400) return t("sessions.hoursAgo", { count: Math.floor(seconds / 3600) });
    return t("sessions.daysAgo", { count: Math.floor(seconds / 86400) });
  };
  const statusLabel = (status: SessionSummary["status"]) =>
    t(`sessions.${status}`);

  const reload = useCallback(async () => {
    setIsLoading(true);
    try {
      const list = await fetchSessions();
      setSessions(list);
      setError(null);
    } catch {
      setError(t("sessions.loadFailed"));
    } finally {
      setIsLoading(false);
    }
  }, [t]);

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

  const handleDelete = useCallback(async (sessionId: string) => {
    setDeletingId(sessionId);
    try {
      await deleteSession(sessionId);
      // 删的是当前会话：让父级做兜底切换（通常是新建会话）
      if (sessionId === currentSessionId) onCurrentSessionDeleted();
      await reload();
    } catch (e) {
      toast(e instanceof Error ? e.message : t("sessions.deleteFailed"), "error");
    } finally {
      setDeletingId(null);
    }
  }, [currentSessionId, onCurrentSessionDeleted, reload, t, toast]);

  const requestDelete = useCallback(async (sessionId: string, summary: string) => {
    const ok = await confirm({
      message: t("sessions.deleteConfirm"),
      description: summary,
      confirmText: t("sessions.deleteAction"),
      danger: true,
    });
    if (ok) void handleDelete(sessionId);
  }, [confirm, handleDelete, t]);

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-2 px-3 py-2 border-b border-border">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted flex-1">
          {t("sessions.title", { count: sessions.length })}
        </span>
        <Tooltip content={t("chat.newSession")} side="bottom">
          <button
            onClick={onNewSession}
            className="text-xs px-2 py-0.5 rounded border border-border text-muted hover:text-content hover:border-primary transition-colors"
          >
            {t("sessions.new")}
          </button>
        </Tooltip>
      </div>
      <div className="flex-1 overflow-y-auto">
        {isLoading && sessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">{t("sidebarPanel.loading")}</div>
        )}
        {!isLoading && sessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">
            {error ? <><span className="text-danger">{error}</span><button className="ml-2 text-content-2 underline" onClick={reload}>{t("sidebarPanel.retry")}</button></> : t("sessions.empty")}
          </div>
        )}
        {sessions.map((session) => {
          const isActive = session.id === currentSessionId;
          const isDeleting = deletingId === session.id;
          return (
            // Tooltip 包裹 span 是 inline-flex，[&>span]:w-full 撑满行宽，
            // 保住 session-row 的整行点击/高亮区域。
            <div key={session.id} className="group/session relative [&>span]:w-full">
              <Tooltip content={t("sessions.recoveryTitle", { point: session.recoveryPoint || t("sessions.noUserMessage") })}>
                <button
                  onClick={() => onSelect(session.id)}
                  aria-current={isActive ? "true" : undefined}
                  className={`session-row ${isDeleting ? "opacity-50" : ""} ${
                    isActive
                      ? "bg-primary/20 text-content"
                      : "text-muted hover:bg-surface-2 hover:text-content"
                  }`}
                >
                  <span className={`session-row-dot is-${session.status}`} />
                  <span className="min-w-0 flex-1">
                    <span className="flex min-w-0 items-center gap-2">
                      <span className="block min-w-0 flex-1 truncate text-xs font-medium">{session.taskSummary || t("sessions.newSession")}</span>
                      <span className={`session-status is-${session.status}`}>{isActive ? t("sessions.current", { status: statusLabel(session.status) }) : statusLabel(session.status)}</span>
                    </span>
                    <span className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-content-4">
                      <span className="truncate font-mono">{session.model || t("sessions.defaultModel")}</span>
                      <span aria-hidden="true">·</span>
                      <span className="shrink-0">{relativeTime(session.updatedAt)}</span>
                    </span>
                    <span className="mt-1 block truncate text-xs text-content-3">
                      {t("sessions.recovery", { turn: session.turnCount > 0 ? `#${session.turnCount}` : "-", point: session.recoveryPoint || t("sessions.noMessage") })}
                    </span>
                  </span>
                </button>
              </Tooltip>
              <Tooltip content={t("sessions.deleteAction")} side="left">
                <button
                  type="button"
                  onClick={() => void requestDelete(session.id, session.taskSummary || t("sessions.newSession"))}
                  disabled={isDeleting}
                  aria-label={t("sessions.deleteAction")}
                  className="absolute right-2 top-1.5 z-10 hidden h-6 w-6 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-danger group-hover/session:grid"
                >
                  <Icon name="trash" size={13} />
                </button>
              </Tooltip>
            </div>
          );
        })}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
