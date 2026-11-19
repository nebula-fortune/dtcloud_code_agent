import { useState, useEffect, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import { fetchSessions, deleteSession, renameSession } from "../../lib/api";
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
  /** App 层注入的确认对话框（useConfirm.confirm），渲染在 AppModals 懒加载壳里。 */
  confirm: (options: import("@dtcloud/shared-ui/hooks/useConfirm").ConfirmOptions) => Promise<boolean>;
  /** 全局快捷键请求聚焦搜索框：递增即触发，消费后由父级复位为 0。 */
  searchFocusKey?: number;
  /** 聚焦请求已消费，父级据此复位 key，避免下次挂载重复聚焦。 */
  onSearchFocusHandled?: () => void;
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
export function SessionList({ currentSessionId, onSelect, onNewSession, refreshKey = 0, onCurrentSessionDeleted, confirm, searchFocusKey = 0, onSearchFocusHandled }: Props) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  // 行内重命名编辑态：正在编辑的会话 id + 草稿
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const renameInputRef = useRef<HTMLInputElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const pendingSearchFocusRef = useRef(false);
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

  // 会话数量是几十条量级，直接在渲染期过滤；匹配标题、恢复点与模型
  //（后者常用于按 provider/model 找历史会话）。
  const needle = query.trim().toLowerCase();
  const visibleSessions = needle
    ? sessions.filter((session) =>
        [session.taskSummary, session.recoveryPoint, session.model]
          .some((field) => field?.toLowerCase().includes(needle)),
      )
    : sessions;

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

  // 全局快捷键（Ctrl+Shift+F）：搜索框已挂载就立即聚焦，尚未加载出列表时
  // 记下请求，等 sessions 落地、搜索框出现后再聚焦。
  useEffect(() => {
    if (!searchFocusKey) return;
    onSearchFocusHandled?.();
    if (searchInputRef.current) {
      searchInputRef.current.focus();
      searchInputRef.current.select();
    } else {
      pendingSearchFocusRef.current = true;
    }
  }, [searchFocusKey, onSearchFocusHandled]);

  useEffect(() => {
    if (!pendingSearchFocusRef.current || !searchInputRef.current) return;
    pendingSearchFocusRef.current = false;
    searchInputRef.current.focus();
    searchInputRef.current.select();
  }, [sessions.length]);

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

  const startRename = useCallback((sessionId: string, currentTitle: string) => {
    setRenamingId(sessionId);
    setRenameDraft(currentTitle);
    // 草稿就绪后聚焦全选（rAF 等编辑输入框挂载）
    requestAnimationFrame(() => {
      renameInputRef.current?.focus();
      renameInputRef.current?.select();
    });
  }, []);

  const commitRename = useCallback(async () => {
    const id = renamingId;
    if (!id) return;
    const title = renameDraft.trim();
    setRenamingId(null);
    if (!title) return;
    try {
      await renameSession(id, title);
      await reload();
    } catch (e) {
      toast(e instanceof Error ? e.message : t("sessions.renameFailed"), "error");
    }
  }, [reload, renameDraft, renamingId, t, toast]);

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-2 px-3 py-2 border-b border-border">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted flex-1">
          {t("sessions.title", { count: visibleSessions.length })}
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
      {sessions.length > 0 && (
        <div className="border-b border-border px-2 py-1.5">
          <input
            ref={searchInputRef}
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              // 有查询时 Esc 只清空输入，不冒泡到全局"收起侧栏"快捷键。
              if (event.key === "Escape" && query) {
                event.preventDefault();
                event.stopPropagation();
                setQuery("");
              }
            }}
            placeholder={t("sessions.searchPlaceholder")}
            aria-label={t("sessions.searchLabel")}
            className="h-7 w-full rounded border border-border bg-base px-2 text-xs text-content outline-none focus:border-primary focus:ring-2 focus:ring-[var(--focus-ring)]"
          />
        </div>
      )}
      <div className="flex-1 overflow-y-auto">
        {isLoading && sessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">{t("sidebarPanel.loading")}</div>
        )}
        {!isLoading && sessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">
            {error ? <><span className="text-danger">{error}</span><button className="ml-2 text-content-2 underline" onClick={reload}>{t("sidebarPanel.retry")}</button></> : t("sessions.empty")}
          </div>
        )}
        {/* 已有数据后轮询失败：不打断列表，仅顶部一条轻量过期提示。 */}
        {error && sessions.length > 0 && (
          <div className="flex items-center gap-2 border-b border-border px-3 py-1.5 text-xs text-content-3">
            <span className="min-w-0 flex-1 truncate">{t("sessions.stale")}</span>
            <button className="shrink-0 text-content-2 underline" onClick={reload}>{t("sidebarPanel.retry")}</button>
          </div>
        )}
        {!isLoading && sessions.length > 0 && visibleSessions.length === 0 && (
          <div className="px-3 py-2 text-xs text-muted">{t("sessions.noMatches")}</div>
        )}
        {visibleSessions.map((session) => {
          const isActive = session.id === currentSessionId;
          const isDeleting = deletingId === session.id;
          const isRenaming = renamingId === session.id;
          // 重命名编辑态：标题行换成输入框（Enter 提交/Esc 取消/失焦提交）
          if (isRenaming) {
            return (
              <div key={session.id} className="session-row bg-surface-2 px-2 py-2">
                <input
                  ref={renameInputRef}
                  value={renameDraft}
                  onChange={(e) => setRenameDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      void commitRename();
                    } else if (e.key === "Escape") {
                      e.preventDefault();
                      setRenamingId(null);
                    }
                  }}
                  onBlur={() => void commitRename()}
                  aria-label={t("sessions.renameAria")}
                  maxLength={80}
                  className="h-7 w-full rounded border border-primary bg-base px-2 text-xs text-content outline-none focus:ring-2 focus:ring-[var(--focus-ring)]"
                />
              </div>
            );
          }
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
              {/* opacity（而非 hidden）保证按钮始终可聚焦：display:none 会让
                  Tab 永远跳过这里；focus-within 让键盘聚焦行内按钮时自显。 */}
              <div className="absolute right-2 top-1.5 z-10 flex gap-0.5 opacity-0 transition-opacity group-hover/session:opacity-100 group-focus-within/session:opacity-100 [@media(hover:none)]:opacity-100">
                <Tooltip content={t("sessions.renameAction")} side="left">
                  <button
                    type="button"
                    onClick={() => startRename(session.id, session.taskSummary || "")}
                    aria-label={t("sessions.renameAction")}
                    className="grid h-6 w-6 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-content"
                  >
                    <Icon name="edit" size={13} />
                  </button>
                </Tooltip>
                <Tooltip content={t("sessions.deleteAction")} side="left">
                  <button
                    type="button"
                    onClick={() => void requestDelete(session.id, session.taskSummary || t("sessions.newSession"))}
                    disabled={isDeleting}
                    aria-label={t("sessions.deleteAction")}
                    className="grid h-6 w-6 place-items-center rounded text-content-3 hover:bg-surface-3 hover:text-danger"
                  >
                    <Icon name="trash" size={13} />
                  </button>
                </Tooltip>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
