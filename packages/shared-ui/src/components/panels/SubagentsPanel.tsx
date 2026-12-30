import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { errorMessage } from "../../lib/errorMessage";
import { useToast } from "../Toast";
import { Icon } from "../Icons";
import { PanelEmptyState, PanelHeader } from "./PanelPrimitives";

/** 子代理运行态快照（与 core `subagent_state::SubagentSnapshot` 的 JSON
 *  契约一一对应，15.3a；desktop Tauri `SubagentSnapshot` 同构）。 */
export interface SubagentSnapshotView {
  id: string;
  kind: "inline_bg" | "cross_process" | string;
  role: string;
  status: "running" | "pending" | "done" | "cancelled" | "blocked" | "error" | string;
  prompt: string;
  result: string | null;
  tokens_prompt: number | null;
  tokens_completion: number | null;
  session_id?: string | null;
  started_at?: string | null;
  last_activity?: string | null;
  result_ref?: string | null;
}

/** 子代理面板传输层：webui 走 serve `/api/subagents*`（session cookie
 *  鉴权），desktop 走 Tauri 命令同构。list = view，cancel = 操作。 */
export interface SubagentsTransport {
  list(): Promise<SubagentSnapshotView[]>;
  cancel(id: string): Promise<boolean>;
}

export interface SubagentsPanelProps {
  transport: SubagentsTransport;
}

/** 状态 → 状态点配色（仅现存设计令牌；blocked 走中性色）。 */
function statusDotClass(status: string): string {
  switch (status) {
    case "running":
      return "bg-primary";
    case "pending":
      return "bg-content-4";
    case "done":
      return "bg-success";
    case "cancelled":
      return "bg-content-4";
    case "error":
    case "blocked":
      return "bg-danger";
    default:
      return "bg-content-4";
  }
}

function statusLabelKey(status: string): string | null {
  const known = ["running", "pending", "done", "cancelled", "blocked", "error"];
  return known.includes(status) ? `subagentsPanel.status.${status}` : null;
}

export function SubagentsPanel({ transport }: SubagentsPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [items, setItems] = useState<SubagentSnapshotView[]>([]);
  const [loading, setLoading] = useState(true);
  const [cancellingIds, setCancellingIds] = useState<Set<string>>(new Set());

  const load = useCallback(async () => {
    try {
      setItems(await transport.list());
    } catch (e) {
      toast(errorMessage(e, t("error.loadFailed")), "error");
    } finally {
      setLoading(false);
    }
  }, [transport, t, toast]);

  usePanelRefresh(load);

  // 运行/排队存在时 2s 轮询兜底：serve 面无事件推送（拉取式），终态
  // 收敛靠轮询；全部终态时不建定时器（零开销，与 TasksPanel 同范式）。
  useEffect(() => {
    if (!items.some((s) => s.status === "running" || s.status === "pending")) return;
    const timer = window.setInterval(() => { void load(); }, 2_000);
    return () => window.clearInterval(timer);
  }, [items, load]);

  const handleCancel = async (s: SubagentSnapshotView) => {
    if (cancellingIds.has(s.id)) return;
    setCancellingIds((prev) => new Set(prev).add(s.id));
    try {
      await transport.cancel(s.id);
      await load();
    } catch (e) {
      toast(errorMessage(e, t("error.updateFailed")), "error");
    } finally {
      setCancellingIds((prev) => {
        const next = new Set(prev);
        next.delete(s.id);
        return next;
      });
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PanelHeader icon="tasks" title={t("subagentsPanel.title")} />
      <div className="min-h-0 flex-1 overflow-y-auto">
        {loading ? (
          <PanelEmptyState>{t("subagentsPanel.loading")}</PanelEmptyState>
        ) : items.length === 0 ? (
          <PanelEmptyState>{t("subagentsPanel.empty")}</PanelEmptyState>
        ) : (
          <ul className="divide-y divide-border/60">
            {items.map((s) => {
              const labelKey = statusLabelKey(s.status);
              const active = s.status === "running" || s.status === "pending";
              return (
                <li key={`${s.kind}-${s.id}`} className="px-3 py-2.5 text-xs">
                  <div className="flex items-center gap-2">
                    <span
                      aria-hidden="true"
                      className={`h-2 w-2 shrink-0 rounded-full ${statusDotClass(s.status)}`}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        <span className="truncate font-semibold text-content">{s.role}</span>
                        {s.kind === "cross_process" && (
                          <span className="shrink-0 rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-content-3">
                            cross
                          </span>
                        )}
                        {(s.tokens_prompt !== null || s.tokens_completion !== null) && (
                          <span className="shrink-0 text-[11px] text-content-3">
                            {s.tokens_prompt ?? 0}+{s.tokens_completion ?? 0}
                          </span>
                        )}
                      </div>
                      <div className="mt-0.5 truncate text-[11px] text-muted">
                        {s.result_ref ? (
                          <span title={s.result_ref}>{s.result_ref}</span>
                        ) : (
                          <span title={s.prompt}>{s.prompt || s.id}</span>
                        )}
                      </div>
                    </div>
                    <span className="shrink-0 text-[11px] text-muted">
                      {labelKey ? t(labelKey) : s.status}
                    </span>
                    {active && (
                      <button
                        type="button"
                        disabled={cancellingIds.has(s.id)}
                        aria-label={t("subagentsPanel.cancel", { id: s.id })}
                        className="shrink-0 rounded p-1 text-content-4 hover:bg-surface-2 hover:text-danger disabled:cursor-wait disabled:opacity-60"
                        onClick={() => handleCancel(s)}
                      >
                        <Icon
                          name={cancellingIds.has(s.id) ? "loading" : "close"}
                          size={14}
                          className={cancellingIds.has(s.id) ? "animate-spin" : ""}
                        />
                      </button>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}
