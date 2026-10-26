import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { errorMessage } from "../../lib/errorMessage";
import { Icon } from "../Icons";
import { useToast } from "../Toast";
import {
  PanelCreateForm,
  PanelEmptyState,
  PanelHeader,
  PanelInput,
  PanelPrimaryButton,
  PanelTextarea,
} from "./PanelPrimitives";

/** automation 定义（Rust 侧 automation_store::Automation 的 JSON 契约，
 *  字段 snake_case 与 /daemon/automation 端点一一对应；desktop 走 daemon
 *  IPC 同构端点）。 */
export interface AutomationRecord {
  id: string;
  name: string;
  cron: string;
  prompt: string;
  session_policy: "shared" | "fresh";
  mode_preset: string;
  enabled: boolean;
  created_at: string;
  last_fired_at: string | null;
  next_run_at: string | null;
  missed_policy: "run_once" | "skip" | "catchup";
}

/** 一次触发的 run 记录（automation_store::AutomationRun 的 JSON 契约）。 */
export interface AutomationRunRecord {
  id: string;
  automation_id: string;
  fired_at: string;
  started_at: string | null;
  finished_at: string | null;
  status: string;
  session_id: string | null;
  task_id: string | null;
  error: string | null;
  missed_count: number;
  denied_count: number;
}

/** 创建/更新的输入体（全部字段进服务端校验：cron 非法/模式未知 → 400）。 */
export interface AutomationInput {
  name: string;
  cron: string;
  prompt: string;
  session_policy?: string;
  mode_preset?: string;
  missed_policy?: string;
  enabled?: boolean;
}

/**
 * automations 面板传输层：webui 走 daemon `--http` 面的
 * /daemon/automation*（session cookie 鉴权），desktop 走 daemon IPC 同构
 * 端点（M4 接线）。查看 = view，创建/启停/删除 = manage。
 */
export interface AutomationsTransport {
  list(): Promise<AutomationRecord[]>;
  create(input: AutomationInput): Promise<AutomationRecord>;
  patch(id: string, patch: Partial<AutomationInput>): Promise<AutomationRecord>;
  remove(id: string): Promise<void>;
  runs(id: string, limit?: number): Promise<AutomationRunRecord[]>;
}

export interface AutomationsPanelProps {
  transport: AutomationsTransport;
}

/** run 状态 → 徽标配色（仅用现存设计令牌：success/danger/中性）。
 *  interrupted 等非常态走中性色，不发明新 class。 */
function runStatusClass(status: string): string {
  switch (status) {
    case "done":
      return "text-success";
    case "failed":
      return "text-danger";
    default:
      return "text-content-4";
  }
}

function formatWhen(value: string | null): string {
  if (!value) return "—";
  // RFC3339 UTC → 本地可读时间（调度统一 UTC 存储，展示按浏览器时区）。
  const dt = new Date(value);
  return Number.isNaN(dt.getTime()) ? value : dt.toLocaleString();
}

export function AutomationsPanel({ transport }: AutomationsPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [items, setItems] = useState<AutomationRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [showCreate, setShowCreate] = useState(false);
  const [saving, setSaving] = useState(false);
  const [name, setName] = useState("");
  const [cron, setCron] = useState("");
  const [prompt, setPrompt] = useState("");
  const [missedPolicy, setMissedPolicy] = useState("run_once");
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [runs, setRuns] = useState<AutomationRunRecord[]>([]);
  const [runsLoading, setRunsLoading] = useState(false);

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

  // 危险操作（删）后不静默：成功/失败都有 toast，列表即刷。
  const handleToggle = async (a: AutomationRecord) => {
    try {
      await transport.patch(a.id, { enabled: !a.enabled });
      await load();
    } catch (e) {
      toast(errorMessage(e, t("error.updateFailed")), "error");
    }
  };

  const handleDelete = async (a: AutomationRecord) => {
    if (!window.confirm(t("automationPanel.confirmDelete", { name: a.name }))) return;
    try {
      await transport.remove(a.id);
      if (expandedId === a.id) {
        setExpandedId(null);
      }
      toast(t("automationPanel.deleted"), "success");
      await load();
    } catch (e) {
      toast(errorMessage(e, t("error.updateFailed")), "error");
    }
  };

  const handleCreate = async () => {
    if (!name.trim() || !cron.trim() || !prompt.trim() || saving) return;
    setSaving(true);
    try {
      await transport.create({
        name: name.trim(),
        cron: cron.trim(),
        prompt: prompt.trim(),
        missed_policy: missedPolicy,
      });
      setName("");
      setCron("");
      setPrompt("");
      setMissedPolicy("run_once");
      setShowCreate(false);
      toast(t("automationPanel.created"), "success");
      await load();
    } catch (e) {
      toast(errorMessage(e, t("automationPanel.createFailed")), "error");
    } finally {
      setSaving(false);
    }
  };

  const toggleRuns = async (a: AutomationRecord) => {
    if (expandedId === a.id) {
      setExpandedId(null);
      return;
    }
    setExpandedId(a.id);
    setRuns([]);
    setRunsLoading(true);
    try {
      setRuns(await transport.runs(a.id, 20));
    } catch (e) {
      toast(errorMessage(e, t("error.loadFailed")), "error");
    } finally {
      setRunsLoading(false);
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PanelHeader
        icon="clock"
        title={t("automationPanel.title")}
        action={
          <button
            type="button"
            aria-label={t("automationPanel.create")}
            className="flex h-7 items-center gap-1 rounded-md px-2 text-xs text-primary hover:bg-surface-2"
            onClick={() => setShowCreate((v) => !v)}
          >
            <Icon name={showCreate ? "close" : "send"} size={13} />
            <span className="hidden sm:inline">{t("automationPanel.create")}</span>
          </button>
        }
      />
      {showCreate && (
        <PanelCreateForm>
          <PanelInput
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={t("automationPanel.fieldName")}
          />
          <PanelInput
            value={cron}
            onChange={(e) => setCron(e.target.value)}
            placeholder={t("automationPanel.fieldCron")}
          />
          <PanelTextarea
            rows={3}
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder={t("automationPanel.fieldPrompt")}
          />
          <label className="flex items-center gap-2 text-xs text-content-3">
            {t("automationPanel.fieldMissedPolicy")}
            <select
              aria-label={t("automationPanel.fieldMissedPolicy")}
              className="h-8 rounded-md border border-border bg-base px-2 text-xs text-content"
              value={missedPolicy}
              onChange={(e) => setMissedPolicy(e.target.value)}
            >
              <option value="run_once">{t("automationPanel.missedRunOnce")}</option>
              <option value="skip">{t("automationPanel.missedSkip")}</option>
              <option value="catchup">{t("automationPanel.missedCatchup")}</option>
            </select>
          </label>
          <PanelPrimaryButton disabled={saving} onClick={handleCreate}>
            {saving ? t("automationPanel.saving") : t("automationPanel.submitCreate")}
          </PanelPrimaryButton>
          <p className="text-[11px] leading-4 text-muted">{t("automationPanel.restrictedNote")}</p>
        </PanelCreateForm>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto">
        {loading ? (
          <PanelEmptyState>{t("automationPanel.loading")}</PanelEmptyState>
        ) : items.length === 0 ? (
          <PanelEmptyState>{t("automationPanel.empty")}</PanelEmptyState>
        ) : (
          <ul className="divide-y divide-border/60">
            {items.map((a) => (
              <li key={a.id} className="px-3 py-2.5 text-xs">
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    aria-pressed={a.enabled}
                    aria-label={
                      a.enabled ? t("automationPanel.disable") : t("automationPanel.enable")
                    }
                    className={`flex h-5 w-9 shrink-0 items-center rounded-full px-0.5 transition-colors ${
                      a.enabled ? "bg-primary" : "bg-border"
                    }`}
                    onClick={() => handleToggle(a)}
                  >
                    <span
                      className={`h-4 w-4 rounded-full bg-white shadow transition-transform ${
                        a.enabled ? "translate-x-4" : ""
                      }`}
                    />
                  </button>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className={`truncate font-semibold ${a.enabled ? "text-content" : "text-muted"}`}>
                        {a.name}
                      </span>
                      <span className="shrink-0 rounded bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-content-3">
                        {a.cron}
                      </span>
                      <span className="hidden shrink-0 rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-content-3 sm:inline">
                        {a.mode_preset}
                      </span>
                    </div>
                    <div className="mt-0.5 truncate text-[11px] text-muted">
                      {t("automationPanel.next")}: {formatWhen(a.next_run_at)}
                      {" · "}
                      {t(`automationPanel.missed.${a.missed_policy}`, {
                        defaultValue: a.missed_policy,
                      })}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="shrink-0 rounded p-1 text-content-4 hover:bg-surface-2 hover:text-content-2"
                    aria-label={t("automationPanel.showRuns")}
                    onClick={() => toggleRuns(a)}
                  >
                    <Icon name={expandedId === a.id ? "close" : "history"} size={14} />
                  </button>
                  <button
                    type="button"
                    className="shrink-0 rounded p-1 text-content-4 hover:bg-surface-2 hover:text-danger"
                    aria-label={t("automationPanel.delete")}
                    onClick={() => handleDelete(a)}
                  >
                    <Icon name="trash" size={14} />
                  </button>
                </div>
                {expandedId === a.id && (
                  <div className="mt-2 rounded-md border border-border/60 bg-surface-2 p-2">
                    {runsLoading ? (
                      <div className="text-[11px] text-muted">{t("automationPanel.loadingRuns")}</div>
                    ) : runs.length === 0 ? (
                      <div className="text-[11px] text-muted">{t("automationPanel.noRuns")}</div>
                    ) : (
                      <ul className="space-y-1">
                        {runs.map((r) => (
                          <li key={r.id} className="text-[11px] leading-4">
                            <span className={`font-semibold ${runStatusClass(r.status)}`}>
                              {r.status}
                            </span>
                            <span className="ml-1.5 text-content-3">{formatWhen(r.fired_at)}</span>
                            {(r.missed_count > 0 || r.denied_count > 0) && (
                              <span className="ml-1.5 text-content-4">
                                missed:{r.missed_count} denied:{r.denied_count}
                              </span>
                            )}
                            {r.error && (
                              <div className="mt-0.5 truncate text-muted" title={r.error}>
                                {r.error}
                              </div>
                            )}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
