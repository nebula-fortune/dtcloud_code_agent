import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriListMemories, tauriSetMemory, tauriDeleteMemory } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";

export function MemoriesPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [memories, setMemories] = useState<Array<{ key: string; value: string }>>([]);
  const [query, setQuery] = useState("");
  const [newKey, setNewKey] = useState("");
  const [newValue, setNewValue] = useState("");
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try { setMemories(await tauriListMemories()); }
    catch (e) { toast(formatError(e, t("error.loadFailed")), "error"); }
  };

  // eslint-disable-next-line react-hooks/exhaustive-deps -- mount-only: 仅在挂载时加载一次
  useEffect(() => { load(); }, []);

  const handleAdd = async () => {
    if (!newKey.trim()) return;
    try {
      await tauriSetMemory(newKey, newValue);
      setNewKey(""); setNewValue("");
      load();
    } catch (e) {
      toast(formatError(e, t("error.updateFailed")), "error");
    }
  };

  const handleDelete = async (key: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name: key }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriDeleteMemory(key);
      load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  const filtered = query ? memories.filter((m) => m.key.toLowerCase().includes(query.toLowerCase()) || m.value.toLowerCase().includes(query.toLowerCase())) : memories;

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="memories" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("memories.title")}</span>
      </div>

      <div className="p-2 border-b border-border">
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("memories.searchPlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
      </div>

      <div className="flex-1 overflow-y-auto p-2">
        {filtered.map((mem) => (
          <div key={mem.key} className="px-2 py-2 hover:bg-surface-2 rounded group">
            <div className="flex items-start gap-2">
              <div className="flex-1 min-w-0">
                <div className="text-sm text-content font-mono">{mem.key}</div>
                <div className="text-xs text-muted mt-0.5 truncate">{mem.value}</div>
              </div>
              <button onClick={() => handleDelete(mem.key)}
                aria-label={t("common.delete")}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            </div>
          </div>
        ))}
        {filtered.length === 0 && <p className="text-xs text-muted text-center mt-4">{t("memories.empty")}</p>}
      </div>

      <div className="p-2 border-t border-border space-y-2 shrink-0">
        <input value={newKey} onChange={(e) => setNewKey(e.target.value)} placeholder={t("memories.keyPlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
        <input value={newValue} onChange={(e) => setNewValue(e.target.value)} placeholder={t("memories.valuePlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
        <button onClick={handleAdd} className="w-full px-3 py-1.5 text-white rounded text-sm"
          style={{ background: "var(--color-primary)" }}>
          {t("common.add")}
        </button>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
