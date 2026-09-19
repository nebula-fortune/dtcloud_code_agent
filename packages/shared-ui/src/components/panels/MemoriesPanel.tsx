import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { useConfirm } from "../../hooks/useConfirm";
import { errorMessage } from "../../lib/errorMessage";
import { Icon } from "../Icons";
import { Tooltip } from "../overlay/Tooltip";
import { ConfirmDialog } from "../ConfirmDialog";
import { useToast } from "../Toast";
import { PanelCreateForm, PanelEmptyState, PanelHeader, PanelInput, PanelPrimaryButton, PanelTextarea } from "./PanelPrimitives";

/** 记忆条目（desktop 由 Tauri list_memories 返回，webui 由 GET /api/memories 返回）。 */
export interface MemoryEntry {
  key: string;
  value: string;
}

/**
 * 记忆面板传输层：desktop 走 Tauri list_memories/set_memory/delete_memory，
 * webui 走 serve /api/memories*（set 语义为新增或覆盖）。
 */
export interface MemoriesTransport {
  list(): Promise<MemoryEntry[]>;
  set(key: string, value: string): Promise<void>;
  delete(key: string): Promise<void>;
}

export interface MemoriesPanelProps {
  transport: MemoriesTransport;
  /** 草稿脏状态上报（编辑未保存 / 新建表单有内容）。宿主据此在
   *  卸载面板（切面板/收侧栏）前弹确认，避免草稿静默丢失。 */
  onDirtyChange?: (dirty: boolean) => void;
}

export function MemoriesPanel({ transport, onDirtyChange }: MemoriesPanelProps) {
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
  const [saving, setSaving] = useState(false);
  // 首载期间用 loading 区分"还没有数据"与"确实没有记忆"，避免空态文案闪现。
  const [loading, setLoading] = useState(true);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  // 草稿脏检测：行内编辑与原值不同，或新建表单填了内容。
  const editOriginal = memories.find((m) => m.key === editingKey)?.value;
  const draftDirty =
    (editingKey !== null && editOriginal !== undefined && editValue !== editOriginal) ||
    (showCreate && (newKey.trim() !== "" || newValue.trim() !== ""));

  useEffect(() => {
    onDirtyChange?.(draftDirty);
    // 卸载（含切面板）时上报 false，宿主残留的脏标记随之清除。
    return () => onDirtyChange?.(false);
  }, [draftDirty, onDirtyChange]);

  const load = async () => {
    try {
      setMemories(await transport.list());
    } catch (e) {
      toast(errorMessage(e, t("error.loadFailed")), "error");
    } finally {
      setLoading(false);
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  const handleAdd = async () => {
    if (!newKey.trim() || saving) return;
    setSaving(true);
    try {
      await transport.set(newKey, newValue);
      setNewKey(""); setNewValue("");
      setShowCreate(false);
      load();
    } catch (e) {
      toast(errorMessage(e, t("error.updateFailed")), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleStartEdit = (mem: MemoryEntry) => {
    setEditingKey(mem.key);
    setEditValue(mem.value);
  };

  const handleSaveEdit = async () => {
    if (!editingKey || saving) return;
    setSaving(true);
    try {
      await transport.set(editingKey, editValue);
      setEditingKey(null);
      setEditValue("");
      load();
    } catch (e) {
      toast(errorMessage(e, t("error.updateFailed")), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (key: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name: key }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await transport.delete(key);
      if (editingKey === key) { setEditingKey(null); setEditValue(""); }
      load();
    } catch (e) {
      toast(errorMessage(e, t("error.deleteFailed")), "error");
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
            <PanelPrimaryButton onClick={handleAdd} disabled={!newKey.trim() || saving}>{t("common.add")}</PanelPrimaryButton>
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
                      disabled={saving}
                      className="rounded px-3 py-1 text-xs text-white disabled:cursor-not-allowed disabled:opacity-50"
                      style={{ background: "var(--color-primary)" }}
                    >
                      {saving ? t("common.saving") : t("common.save")}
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
                  <Tooltip content={t("common.edit")}>
                    <button
                      onClick={() => handleStartEdit(mem)}
                      aria-label={t("common.edit")}
                      className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
                    >
                      <Icon name="settings" size={13} />
                    </button>
                  </Tooltip>
                  <Tooltip content={t("common.delete")}>
                    <button
                      onClick={() => handleDelete(mem.key)}
                      aria-label={t("common.delete")}
                      className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-danger"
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
          loading
            ? <PanelEmptyState>{t("common.loading")}</PanelEmptyState>
            : memories.length === 0
              ? <PanelEmptyState>{t("memories.empty")}</PanelEmptyState>
              : <p className="mt-4 text-center text-xs text-muted">{t("memories.noMatch")}</p>
        )}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
