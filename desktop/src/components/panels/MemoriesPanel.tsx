import { useState } from "react";
import { useTranslation } from "react-i18next";
import { tauriListMemories, tauriSetMemory, tauriDeleteMemory } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelCreateForm, PanelEmptyState, PanelHeader, PanelInput, PanelPrimaryButton, PanelTextarea } from "./PanelPrimitives";

type MemoryEntry = { key: string; value: string };

export function MemoriesPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [memories, setMemories] = useState<MemoryEntry[]>([]);
  const [query, setQuery] = useState("");
  const [showCreate, setShowCreate] = useState(false);
  const [newKey, setNewKey] = useState("");
  const [newValue, setNewValue] = useState("");
  // 正在编辑的条目 key；value 草稿单独存，保存前不影响列表展示
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [editValue, setEditValue] = useState("");
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try { setMemories(await tauriListMemories()); }
    catch (e) { toast(formatError(e, t("error.loadFailed")), "error"); }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  const handleAdd = async () => {
    if (!newKey.trim()) return;
    try {
      await tauriSetMemory(newKey, newValue);
      setNewKey(""); setNewValue("");
      setShowCreate(false);
      load();
    } catch (e) {
      toast(formatError(e, t("error.updateFailed")), "error");
    }
  };

  const handleStartEdit = (mem: MemoryEntry) => {
    setEditingKey(mem.key);
    setEditValue(mem.value);
  };

  const handleSaveEdit = async () => {
    if (!editingKey) return;
    try {
      await tauriSetMemory(editingKey, editValue);
      setEditingKey(null);
      setEditValue("");
      load();
    } catch (e) {
      toast(formatError(e, t("error.updateFailed")), "error");
    }
  };

  const handleDelete = async (key: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name: key }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriDeleteMemory(key);
      if (editingKey === key) { setEditingKey(null); setEditValue(""); }
      load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  const filtered = query
    ? memories.filter((m) => m.key.toLowerCase().includes(query.toLowerCase()) || m.value.toLowerCase().includes(query.toLowerCase()))
    : memories;

  return (
    <div className="flex flex-col h-full">
      <PanelHeader
        icon="memories"
        title={t("memories.title")}
        action={
          <button
            onClick={() => setShowCreate(!showCreate)}
            className="h-7 rounded px-2 text-xs font-medium text-muted hover:bg-surface-3 hover:text-content"
          >
            {showCreate ? t("common.cancel") : t("memories.newBtn")}
          </button>
        }
      />

      <div className="border-b border-border p-2">
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("memories.searchPlaceholder")}
          aria-label={t("memories.searchPlaceholder")}
          className="h-9 w-full rounded border border-border bg-base px-3 text-sm text-content outline-none focus:border-primary"
        />
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <PanelCreateForm>
            <PanelInput value={newKey} onChange={(e) => setNewKey(e.target.value)} placeholder={t("memories.keyPlaceholder")} />
            <PanelTextarea value={newValue} onChange={(e) => setNewValue(e.target.value)} placeholder={t("memories.valuePlaceholder")} rows={3} />
            <PanelPrimaryButton onClick={handleAdd} disabled={!newKey.trim()}>{t("common.add")}</PanelPrimaryButton>
          </PanelCreateForm>
        )}

        {filtered.map((mem) => {
          const isEditing = editingKey === mem.key;
          return (
            <div key={mem.key} className="group rounded px-2 py-2 hover:bg-surface-2">
              {isEditing ? (
                <div className="space-y-2">
                  <div className="font-mono text-sm text-content">{mem.key}</div>
                  <textarea
                    value={editValue}
                    onChange={(e) => setEditValue(e.target.value)}
                    aria-label={`${mem.key} ${t("memories.valuePlaceholder")}`}
                    className="h-24 w-full resize-none rounded border border-border bg-base px-2 py-1.5 text-xs text-content outline-none focus:border-primary"
                  />
                  <div className="flex justify-end gap-2">
                    <button
                      onClick={() => { setEditingKey(null); setEditValue(""); }}
                      className="rounded px-2 py-1 text-xs text-muted hover:text-content"
                    >
                      {t("common.cancel")}
                    </button>
                    <button
                      onClick={handleSaveEdit}
                      className="rounded px-3 py-1 text-xs text-white"
                      style={{ background: "var(--color-primary)" }}
                    >
                      {t("common.save")}
                    </button>
                  </div>
                </div>
              ) : (
                <div className="flex items-start gap-2">
                  <div className="min-w-0 flex-1">
                    <div className="font-mono text-sm text-content">{mem.key}</div>
                    {/* 长值显示两行，全文靠编辑态查看/修改 */}
                    <div className="mt-0.5 line-clamp-2 text-xs text-muted">{mem.value}</div>
                  </div>
                  <Tooltip content={t("common.save")}>
                    <button
                      onClick={() => handleStartEdit(mem)}
                      aria-label={t("common.save")}
                      className="shrink-0 p-1 text-muted hover:text-content"
                    >
                      <Icon name="settings" size={13} />
                    </button>
                  </Tooltip>
                  <Tooltip content={t("common.delete")}>
                    <button
                      onClick={() => handleDelete(mem.key)}
                      aria-label={t("common.delete")}
                      className="shrink-0 p-1 text-muted hover:text-danger"
                    >
                      <Icon name="trash" size={13} />
                    </button>
                  </Tooltip>
                </div>
              )}
            </div>
          );
        })}

        {filtered.length === 0 && (
          memories.length === 0
            ? <PanelEmptyState>{t("memories.empty")}</PanelEmptyState>
            : <p className="mt-4 text-center text-xs text-muted">{t("memories.noMatch")}</p>
        )}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
