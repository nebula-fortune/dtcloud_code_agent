import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useSessions } from "../../hooks/useSessions";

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
 * 状态徽标只承诺我们真知道的事：
 * - `当前` —— 来自后端 `active_session_id`
 * - `更新时间 + 消息数` —— 来自 session_store 的持久化字段
 * 运行中/待审批之类的运行态在 PR3（多线程并行）引入运行态注册表后再补，
 * 现在不假装知道。
 */
export function SessionMenu({ sessionId, onSwitch, onNew, disabled }: SessionMenuProps) {
  const { t } = useTranslation();
  const { sessions, loading, refresh } = useSessions();
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);

  const toggle = useCallback(() => {
    setOpen((prev) => {
      const next = !prev;
      if (next) void refresh();
      return next;
    });
  }, [refresh]);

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
                  </span>
                  <span className="text-[10px] text-muted">
                    {session.updated_at} · {session.message_count} {t("chat.sessions.messages")}
                  </span>
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
