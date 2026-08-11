import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriListAgents, tauriCreateAgent, tauriDeleteAgent, tauriListSubagents } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "../common/Icons";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";

export function AgentPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [agents, setAgents] = useState<Array<{ name: string; description: string; model?: string; builtin: boolean }>>([]);
  const [, setSubagents] = useState<Array<Record<string, unknown>>>([]);
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newPrompt, setNewPrompt] = useState("");
  const [newModel, setNewModel] = useState("");
  const [creating, setCreating] = useState(false);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try {
      setAgents(await tauriListAgents());
      setSubagents(await tauriListSubagents());
    } catch (e) {
      toast(formatError(e, t("error.loadFailed")), "error");
    }
  };

  // eslint-disable-next-line react-hooks/exhaustive-deps -- mount-only: 仅在挂载时加载一次
  useEffect(() => { load(); }, []);

  const handleCreate = async () => {
    if (!newName.trim() || creating) return;
    setCreating(true);
    try {
      await tauriCreateAgent(newName, newDesc, newPrompt, newModel || undefined);
      setNewName(""); setNewDesc(""); setNewPrompt(""); setNewModel("");
      setShowCreate(false);
      load();
    } catch (e) {
      toast(formatError(e, t("error.createFailed")), "error");
    } finally {
      setCreating(false);
    }
  };

  const handleDelete = async (name: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriDeleteAgent(name);
      load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <div className="flex items-center">
          <Icon name="agent" size={16} className="text-primary" />
          <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("agent.title")}</span>
        </div>
        <button onClick={() => setShowCreate(!showCreate)} className="text-xs text-muted hover:text-content">
          {showCreate ? t("common.cancel") : t("agent.newAgent")}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <div className="mb-4 p-3 bg-surface-2 rounded space-y-2">
            <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder={t("agent.namePlaceholder")}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <input value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder={t("agent.descPlaceholder")}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <input value={newModel} onChange={(e) => setNewModel(e.target.value)} placeholder={t("agent.modelPlaceholder")}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <textarea value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder={t("agent.promptPlaceholder")} rows={4}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-none" />
            <button onClick={handleCreate} disabled={creating || !newName.trim()}
              className="w-full px-3 py-1.5 text-white rounded text-sm disabled:opacity-50 disabled:cursor-not-allowed"
              style={{ background: "var(--color-primary)" }}>
              {t("common.create")}
            </button>
          </div>
        )}

        {agents.map((agent) => (
          <div key={agent.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="agent" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{agent.name}</div>
              <div className="text-xs text-muted truncate">{agent.description}</div>
            </div>
            {agent.builtin ? (
              <span className="text-xs px-1.5 py-0.5 rounded shrink-0" style={{ background: "var(--bg-tertiary)", color: "var(--text-muted)" }}>{t("agent.builtin")}</span>
            ) : (
              <button onClick={() => handleDelete(agent.name)}
                aria-label={t("common.delete")}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            )}
          </div>
        ))}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
