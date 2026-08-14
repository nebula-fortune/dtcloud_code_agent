import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriListRules, tauriSaveRule, tauriCreateRule, tauriDeleteRule } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelHeader, PanelInput } from "./PanelPrimitives";

export function RulesPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [rules, setRules] = useState<Array<{ path: string; name: string; content: string }>>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [editContent, setEditContent] = useState("");
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try {
      const list = await tauriListRules();
      setRules(list);
      if (list.length > 0 && !selected) {
        const first = list[0];
        if (first) {
          setSelected(first.path);
          setEditContent(first.content);
        }
      }
    } catch (e) {
      toast(formatError(e, t("error.loadFailed")), "error");
    }
  };

  // eslint-disable-next-line react-hooks/exhaustive-deps -- mount-only: 仅在挂载时加载一次
  useEffect(() => { load(); }, []);

  const handleSelect = (path: string, content: string) => {
    setSelected(path);
    setEditContent(content);
  };

  const handleSave = async () => {
    if (!selected) return;
    try {
      await tauriSaveRule(selected, editContent);
      toast(t("rules.saved"), "success");
    } catch (e) {
      toast(formatError(e, t("error.updateFailed")), "error");
    }
  };

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateRule(newName, "");
      setNewName("");
      setShowCreate(false);
      load();
    } catch (e) {
      toast(formatError(e, t("error.createFailed")), "error");
    }
  };

  const handleDelete = async (path: string) => {
    const name = rules.find((rule) => rule.path === path)?.name ?? path;
    if (!await confirm({ message: t("error.deleteConfirm", { name }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriDeleteRule(path);
      load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  const selectedRule = rules.find((r) => r.path === selected);

  return (
    <div className="flex flex-col h-full">
      <PanelHeader
        icon="rules"
        title={t("rules.title")}
        action={<button onClick={() => setShowCreate(!showCreate)} className="h-7 rounded px-2 text-xs font-medium text-muted hover:bg-surface-3 hover:text-content">{showCreate ? t("common.cancel") : t("rules.newBtn")}</button>}
      />

      <div className="flex flex-1 min-h-0">
        {/* Rule list */}
        <div className="w-48 border-r border-border overflow-y-auto">
          {showCreate && (
            <div className="p-2 border-b border-border">
              <PanelInput value={newName} onChange={(e) => setNewName(e.target.value)} placeholder={t("rules.namePlaceholder")}
                onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) handleCreate(); }}
                className="h-8" />
            </div>
          )}
          {rules.map((rule) => (
            <div key={rule.path} className={`group flex items-center ${selected === rule.path ? "border-l-2 border-primary bg-surface-3" : "hover:bg-surface-2"}`}>
              <button type="button" onClick={() => handleSelect(rule.path, rule.content)} aria-pressed={selected === rule.path} className="flex min-w-0 flex-1 items-center gap-2 px-3 py-2 text-left outline-none">
                <Icon name="rules" size={14} className="shrink-0 text-muted" />
                <span className="flex-1 truncate text-sm text-content-2">{rule.name}</span>
              </button>
              <button onClick={(e) => { e.stopPropagation(); handleDelete(rule.path); }}
                aria-label={t("common.delete")}
                className="mr-2 shrink-0 text-muted opacity-0 hover:text-danger group-hover:opacity-100 group-focus-within:opacity-100">
                <Icon name="trash" size={12} />
              </button>
            </div>
          ))}
        </div>

        {/* Editor */}
        <div className="flex-1 flex flex-col">
          {selectedRule ? (
            <>
              <div className="flex items-center justify-between px-3 py-1.5 border-b border-border">
                <span className="text-xs text-muted">{selectedRule.name}</span>
                <button onClick={handleSave} className="text-xs text-muted hover:text-content flex items-center gap-1">
                  <Icon name="save" size={14} /> {t("rules.save")}
                </button>
              </div>
              <textarea
                value={editContent}
                onChange={(e) => setEditContent(e.target.value)}
                className="flex-1 px-3 py-2 bg-base text-content text-sm font-mono outline-none resize-none"
                placeholder={t("rules.contentPlaceholder")}
              />
            </>
          ) : (
            <div className="flex-1 flex items-center justify-center text-muted text-sm">{t("rules.selectPrompt")}</div>
          )}
        </div>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
