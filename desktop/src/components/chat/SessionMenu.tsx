import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useSessions } from "../../hooks/useSessions";
import {
  tauriSessionRuntimeList,
  tauriSessionWorktreeCreate,
  tauriSessionWorktreeOrphans,
  tauriSessionWorktreePrune,
  tauriSessionWorktreeRelease,
  type OrphanWorktreeDto,
  type SessionRuntimeDto,
} from "../../lib/tauri";

/**
 * 运行态 → i18n key。
 *
 * `idle` 与未知状态返回 null（不显示徽标）：没有在跑、也没有历史终态时画一个
 * 「空闲」标签只是噪声。`done`/`failed` 是上一轮的终态，有信息量，保留。
 */
export function statusLabelKey(status?: string): string | null {
  switch (status) {
    case "running":
      return "chat.sessions.status.running";
    case "queued":
      return "chat.sessions.status.queued";
    case "done":
      return "chat.sessions.status.done";
    case "failed":
      return "chat.sessions.status.failed";
    default:
      return null;
  }
}

interface SessionMenuProps {
  /** 当前会话 id（来自 useChat），用于打「当前」徽标。 */
  sessionId?: string;
  /** 切到某个已有会话（后端 session_open + 历史回放）。 */
  onSwitch: (id: string) => Promise<void> | void;
  /** 新建会话。 */
  onNew: () => Promise<void> | void;
  /** 有 turn 正在跑时禁用切换，避免把进行中的对话切走。 */
  disabled?: boolean;
}

/**
 * 会话线程下拉（对话面板头部入口）。
 *
 * 对标 Codex app / Cursor 2.0 的「thread 列表 + 状态」：一眼看到有哪些会话、
 * 哪个是当前、各自有多少轮，点一下就切过去。
 *
 * 状态徽标：
 * - `当前` —— 来自后端 `active_session_id`
 * - `运行中 / 排队中 / 完成 / 失败` —— 来自运行态注册表（`session_runtime_list`）
 * - `更新时间 + 消息数` —— 来自 session_store 的持久化字段
 */
export function SessionMenu({ sessionId, onSwitch, onNew, disabled }: SessionMenuProps) {
  const { t } = useTranslation();
  const { sessions, loading, refresh } = useSessions();
  const [open, setOpen] = useState(false);
  const [runtimeById, setRuntimeById] = useState<Record<string, SessionRuntimeDto>>({});
  const [orphans, setOrphans] = useState<OrphanWorktreeDto[]>([]);
  const rootRef = useRef<HTMLDivElement | null>(null);

  // 列表、运行态、孤儿一起刷新：徽标与回收入口都是附加信息，拿不到就退化为空。
  const refreshAll = useCallback(async () => {
    await refresh();
    try {
      const rows = await tauriSessionRuntimeList();
      setRuntimeById(Object.fromEntries(rows.map((row) => [row.session_id, row])));
    } catch {
      setRuntimeById({});
    }
    try {
      setOrphans(await tauriSessionWorktreeOrphans());
    } catch {
      setOrphans([]);
    }
  }, [refresh]);

  const toggle = useCallback(() => {
    setOpen((prev) => {
      const next = !prev;
      if (next) void refreshAll();
      return next;
    });
  }, [refreshAll]);

  // 点击外部 / Esc 关闭
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const handleSwitch = async (id: string) => {
    if (id === sessionId) {
      setOpen(false);
      return;
    }
    await onSwitch(id);
    setOpen(false);
  };

  const handleNew = async () => {
    await onNew();
    setOpen(false);
  };

  // 当前会话的工作区开关（worktree 隔离的 UI 入口）。
  const currentWorktree = sessionId ? (runtimeById[sessionId]?.worktree_branch ?? null) : null;

  const handleCreateWorktree = async () => {
    if (!sessionId) return;
    try {
      await tauriSessionWorktreeCreate(sessionId);
      await refreshAll();
    } catch {
      // 建失败（非 git 仓库等）不阻塞菜单：下次打开会看到真实状态。
    }
  };

  const handleReleaseWorktree = async (discard: boolean) => {
    if (!sessionId) return;
    try {
      await tauriSessionWorktreeRelease(sessionId, discard);
      await refreshAll();
    } catch {
      // 同上：释放失败时状态以刷新结果为准。
    }
  };

  const handlePruneOrphans = async () => {
    try {
      await tauriSessionWorktreePrune();
      await refreshAll();
    } catch {
      // 清理失败就以刷新结果为准，不弹模态打断对话。
    }
  };

  return (
    <div className="relative" ref={rootRef}>
      <Tooltip content={t("chat.sessions.title")}>
        <button
          type="button"
          onClick={toggle}
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-label={t("chat.sessions.title")}
          data-testid="session-menu-trigger"
          className="grid h-7 w-7 place-items-center rounded-md text-muted hover:bg-surface-3 hover:text-content"
        >
          <Icon name="history" size={14} />
        </button>
      </Tooltip>

      {open && (
        <div
          role="dialog"
          aria-label={t("chat.sessions.title")}
          data-testid="session-menu"
          className="absolute right-0 top-8 z-30 w-[300px] overflow-hidden rounded-md border border-border bg-surface shadow-[var(--shadow-md)]"
        >
          <div className="flex items-center justify-between border-b border-border px-3 py-2">
            <span className="text-xs font-semibold text-content">{t("chat.sessions.title")}</span>
            <button
              type="button"
              onClick={handleNew}
              disabled={disabled}
              className="rounded-md px-2 py-1 text-[11px] text-primary hover:bg-surface-2 disabled:opacity-50"
            >
              + {t("chat.sessions.new")}
            </button>
          </div>

          <div className="max-h-[320px] overflow-y-auto py-1">
            {loading && sessions.length === 0 && (
              <div className="px-3 py-2 text-[11px] text-muted">{t("chat.sessions.loading")}</div>
            )}
            {!loading && sessions.length === 0 && (
              <div className="px-3 py-2 text-[11px] text-muted">{t("chat.sessions.empty")}</div>
            )}
            {sessions.map((session) => {
              const isCurrent = session.id === sessionId;
              return (
                <button
                  key={session.id}
                  type="button"
                  onClick={() => void handleSwitch(session.id)}
                  disabled={disabled && !isCurrent}
                  data-testid="session-menu-item"
                  data-current={isCurrent ? "true" : undefined}
                  className={`flex w-full flex-col gap-0.5 px-3 py-2 text-left hover:bg-surface-2 disabled:opacity-50 ${
                    isCurrent ? "bg-primary-light/40" : ""
                  }`}
                >
                  <span className="flex items-center gap-1.5">
                    <span className="truncate text-xs text-content">
                      {session.task_summary || t("chat.sessions.untitled")}
                    </span>
                    {isCurrent && (
                      <span className="shrink-0 rounded-sm bg-primary px-1 text-[9px] text-white">
                        {t("chat.sessions.current")}
                      </span>
                    )}
                    {(() => {
                      const runtime = runtimeById[session.id];
                      const statusKey = statusLabelKey(runtime?.status);
                      if (!statusKey) return null;
                      const running = runtime?.status === "running";
                      return (
                        <span
                          data-testid="session-status"
                          data-status={runtime?.status}
                          className={`shrink-0 text-[9px] ${running ? "text-primary" : "text-muted"}`}
                        >
                          {t(statusKey)}
                        </span>
                      );
                    })()}
                    {runtimeById[session.id]?.worktree_branch && (
                      <span
                        data-testid="session-worktree"
                        className="shrink-0 rounded-sm bg-surface-2 px-1 text-[9px] text-muted"
                        title={runtimeById[session.id]?.worktree_path ?? ""}
                      >
                        {runtimeById[session.id]?.worktree_branch}
                      </span>
                    )}
                  </span>
                  <span className="text-[10px] text-muted">
                    {session.updated_at} · {session.message_count} {t("chat.sessions.messages")}
                  </span>
                </button>
              );
            })}
          </div>

          {/* 当前会话的工作区开关：worktree 隔离的 UI 入口 */}
          <div className="border-t border-border px-3 py-2" data-testid="session-worktree-actions">            {currentWorktree ? (
              <div className="flex items-center justify-between gap-2">
                <span className="truncate text-[10px] text-muted">{currentWorktree}</span>
                <span className="flex shrink-0 gap-1">
                  <button
                    type="button"
                    onClick={() => void handleReleaseWorktree(false)}
                    data-testid="worktree-keep"
                    className="rounded-md px-2 py-1 text-[11px] text-primary hover:bg-surface-2"
                  >
                    {t("chat.sessions.worktree.keep")}
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleReleaseWorktree(true)}
                    data-testid="worktree-discard"
                    className="rounded-md px-2 py-1 text-[11px] text-muted hover:bg-surface-2"
                  >
                    {t("chat.sessions.worktree.discard")}
                  </button>
                </span>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => void handleCreateWorktree()}
                disabled={!sessionId || disabled}
                data-testid="worktree-create"
                className="w-full rounded-md px-2 py-1 text-left text-[11px] text-primary hover:bg-surface-2 disabled:opacity-50"
              >
                + {t("chat.sessions.worktree.create")}
              </button>
            )}
            {orphans.length > 0 && (
              <div
                className="mt-1 flex items-center justify-between gap-2"
                data-testid="worktree-orphans"
              >
                <span className="truncate text-[10px] text-muted">
                  {t("chat.sessions.worktree.orphans", { count: orphans.length })}
                </span>
                <button
                  type="button"
                  onClick={() => void handlePruneOrphans()}
                  data-testid="worktree-prune"
                  className="shrink-0 rounded-md px-2 py-1 text-[11px] text-muted hover:bg-surface-2"
                >
                  {t("chat.sessions.worktree.cleanup")}
                </button>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
