import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { useConfirm } from "../../hooks/useConfirm";
import { errorMessage } from "../../lib/errorMessage";
import { Icon } from "../Icons";
import { Tooltip } from "../overlay/Tooltip";
import { ConfirmDialog } from "../ConfirmDialog";
import { useToast } from "../Toast";
import { PanelCreateForm, PanelEmptyState, PanelHeader, PanelInput, PanelPrimaryButton } from "./PanelPrimitives";

/** 规则文件（desktop 由 Tauri list_rules 返回，webui 由 GET /api/rules 返回）。 */
export interface RuleFile {
  name: string;
  path: string;
  source: "global" | "project";
  content: string;
}

/**
 * 规则面板传输层：desktop 走 Tauri list_rules/save_rule/create_rule/delete_rule，
 * webui 走 serve /api/rules*（create 冲突 409 经 Error.message 透出）。
 */
export interface RulesTransport {
  list(): Promise<RuleFile[]>;
  create(name: string, content: string): Promise<void>;
  save(path: string, content: string): Promise<void>;
  delete(path: string): Promise<void>;
}

export interface RulesPanelProps {
  transport: RulesTransport;
  /** 草稿脏状态上报（编辑未保存 / 新建表单有内容）。宿主据此在
   *  卸载面板（切面板/收侧栏）前弹确认，避免草稿静默丢失。 */
  onDirtyChange?: (dirty: boolean) => void;
}

/** 侧栏面板最窄 280px，双栏（列表+编辑器）会把编辑器压到 90px 以下，
 *  因此采用单栏纵向布局：列表在上、选中规则的编辑卡在下。 */
export function RulesPanel({ transport, onDirtyChange }: RulesPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [rules, setRules] = useState<RuleFile[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  // 选中规则加载时的原始内容，用于 dirty 检测；切换前有未保存修改要先确认
  const [originalContent, setOriginalContent] = useState("");
  const [editContent, setEditContent] = useState("");
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [creating, setCreating] = useState(false);
  const [saving, setSaving] = useState(false);
  // 首载期间用 loading 区分"还没有数据"与"确实没有规则"，避免空态文案闪现。
  const [loading, setLoading] = useState(true);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const isDirty = selected !== null && editContent !== originalContent;
  // 新建表单填了名字也算草稿（取消/卸载会丢）。
  const draftDirty = isDirty || (showCreate && newName.trim() !== "");

  useEffect(() => {
    onDirtyChange?.(draftDirty);
    // 卸载（含切面板）时上报 false，宿主残留的脏标记随之清除。
    return () => onDirtyChange?.(false);
  }, [draftDirty, onDirtyChange]);

  const applySelection = (path: string, content: string) => {
    setSelected(path);
    setOriginalContent(content);
    setEditContent(content);
  };

  const load = async () => {
    try {
      const list = await transport.list();
      setRules(list);
      if (list.length > 0 && !selected) {
        const first = list[0];
        if (first) applySelection(first.path, first.content);
      }
    } catch (e) {
      toast(errorMessage(e, t("error.loadFailed")), "error");
    } finally {
      setLoading(false);
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  const handleSelect = async (path: string, content: string) => {
    if (path === selected) return;
    if (isDirty) {
      const ok = await confirm({ message: t("rules.discardConfirm"), danger: true, confirmText: t("rules.discard") });
      if (!ok) return;
    }
    applySelection(path, content);
  };

  const handleSave = async () => {
    if (!selected || !isDirty || saving) return;
    setSaving(true);
    try {
      await transport.save(selected, editContent);
      setOriginalContent(editContent);
      setRules((prev) => prev.map((r) => (r.path === selected ? { ...r, content: editContent } : r)));
      toast(t("rules.saved"), "success");
    } catch (e) {
      toast(errorMessage(e, t("error.updateFailed")), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleCreate = async () => {
    if (!newName.trim() || creating) return;
    setCreating(true);
    try {
      await transport.create(newName, "");
      setNewName("");
      setShowCreate(false);
      load();
    } catch (e) {
      toast(errorMessage(e, t("error.createFailed")), "error");
    } finally {
      setCreating(false);
    }
  };

  const handleDelete = async (path: string) => {
    const rule = rules.find((r) => r.path === path);
    const name = rule?.name ?? path;
    // 删除当前正在编辑且有未保存修改的规则时，一并提示丢弃
    const discardingEdits = path === selected && isDirty;
    const message = discardingEdits ? t("rules.discardDeleteConfirm", { name }) : t("error.deleteConfirm", { name });
    if (!await confirm({ message, confirmText: t("common.delete"), danger: true })) return;
    try {
      await transport.delete(path);
      if (path === selected) {
        setSelected(null);
        setOriginalContent("");
        setEditContent("");
      }
      load();
    } catch (e) {
      toast(errorMessage(e, t("error.deleteFailed")), "error");
    }
  };

  const selectedRule = rules.find((r) => r.path === selected);

  return (
    <div className="flex flex-col h-full">
      <PanelHeader
        icon="rules"
        title={t("rules.title")}
        action={
          <button
            onClick={() => setShowCreate(!showCreate)}
            className="h-7 rounded px-2 text-xs font-medium text-muted hover:bg-surface-3 hover:text-content"
          >
            {showCreate ? t("common.cancel") : t("rules.newBtn")}
          </button>
        }
      />

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <PanelCreateForm>
            <PanelInput
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              placeholder={t("rules.namePlaceholder")}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) handleCreate(); }}
            />
            <PanelPrimaryButton onClick={handleCreate} disabled={!newName.trim() || creating}>
              {creating ? t("common.saving") : t("common.create")}
            </PanelPrimaryButton>
          </PanelCreateForm>
        )}

        {rules.map((rule) => (
          <div
            key={rule.path}
            className={`group flex items-center rounded ${selected === rule.path ? "bg-surface-3" : "hover:bg-surface-2"}`}
            style={selected === rule.path ? { borderLeft: "3px solid var(--color-primary)" } : { borderLeft: "3px solid transparent" }}
          >
            <button
              type="button"
              onClick={() => handleSelect(rule.path, rule.content)}
              aria-pressed={selected === rule.path}
              className="flex min-w-0 flex-1 items-center gap-2 py-2 pl-2 pr-1 text-left outline-none"
            >
              <Icon name="rules" size={14} className="shrink-0 text-muted" />
              <span className="flex-1 truncate text-sm text-content-2">{rule.name}</span>
            </button>
            <Tooltip content={t("common.delete")}>
              <button
                onClick={(e) => { e.stopPropagation(); handleDelete(rule.path); }}
                aria-label={t("common.delete")}
                className="mr-2 shrink-0 p-1 text-muted opacity-0 hover:text-danger group-hover:opacity-100 group-focus-within:opacity-100"
              >
                <Icon name="trash" size={12} />
              </button>
            </Tooltip>
          </div>
        ))}

        {rules.length === 0 && !showCreate && (
          <PanelEmptyState>{loading ? t("common.loading") : t("rules.empty")}</PanelEmptyState>
        )}

        {/* 选中规则的编辑卡：与列表同栏，dirty 就地提示 */}
        {selectedRule && (
          <section className="mt-4 space-y-2">
            <div className="flex items-center justify-between gap-2">
              <h4 className="min-w-0 truncate text-xs font-semibold uppercase tracking-wide text-muted">{selectedRule.name}</h4>
              <div className="flex shrink-0 items-center gap-2">
                {isDirty && (
                  <span className="text-xs" style={{ color: "var(--color-warning)" }}>{t("rules.unsavedChanges")}</span>
                )}
                <button
                  onClick={handleSave}
                  disabled={!isDirty || saving}
                  className="flex items-center gap-1 rounded border border-border px-2 py-1 text-xs text-muted transition-colors hover:text-content disabled:cursor-not-allowed disabled:opacity-50"
                >
                  <Icon name="save" size={13} />
                  {saving ? t("common.saving") : t("rules.save")}
                </button>
              </div>
            </div>
            <textarea
              value={editContent}
              onChange={(e) => setEditContent(e.target.value)}
              placeholder={t("rules.contentPlaceholder")}
              aria-label={`${selectedRule.name} ${t("rules.contentPlaceholder")}`}
              className="h-72 w-full resize-none rounded border border-border bg-base px-3 py-2 text-sm text-content outline-none focus:border-primary"
            />
          </section>
        )}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
