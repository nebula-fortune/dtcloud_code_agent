import { useState } from "react";
import { useTranslation } from "react-i18next";
import { tauriListAgents, tauriCreateAgent, tauriDeleteAgent } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelCreateForm, PanelEmptyState, PanelHeader, PanelInput, PanelPrimaryButton, PanelTextarea } from "./PanelPrimitives";

export function AgentPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [agents, setAgents] = useState<Array<{ name: string; description: string; model?: string; builtin: boolean }>>([]);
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
    } catch (e) {
      toast(formatError(e, t("error.loadFailed")), "error");
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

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
      <PanelHeader
        icon="agent"
        title={t("agent.title")}
        action={<button onClick={() => setShowCreate(!showCreate)} className="h-7 rounded px-2 text-xs font-medium text-muted hover:bg-surface-3 hover:text-content">{showCreate ? t("common.cancel") : t("agent.newAgent")}</button>}
      />

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <PanelCreateForm>
            <PanelInput value={newName} onChange={(e) => setNewName(e.target.value)} placeholder={t("agent.namePlaceholder")} />
            <PanelInput value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder={t("agent.descPlaceholder")} />
            <PanelInput value={newModel} onChange={(e) => setNewModel(e.target.value)} placeholder={t("agent.modelPlaceholder")} />
            <PanelTextarea value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder={t("agent.promptPlaceholder")} rows={4} />
            <PanelPrimaryButton onClick={handleCreate} disabled={creating || !newName.trim()}>
              {creating && <Icon name="loading" size={14} className="animate-spin" />}
              {t("common.create")}
            </PanelPrimaryButton>
          </PanelCreateForm>
        )}

        {agents.map((agent) => (
          <div key={agent.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="agent" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{agent.name}</div>
              <div className="text-xs text-muted truncate">{agent.description}</div>
            </div>
            {agent.builtin ? (
              <span className="shrink-0 rounded bg-surface-3 px-1.5 py-0.5 text-xs text-muted">{t("agent.builtin")}</span>
            ) : (
              <button onClick={() => handleDelete(agent.name)}
                aria-label={t("agent.delete", { name: agent.name })}
                className="opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="trash" size={14} />
              </button>
            )}
          </div>
        ))}
        {agents.length === 0 && !showCreate && <PanelEmptyState>{t("agent.empty")}</PanelEmptyState>}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
