import { useState } from "react";
import { useTranslation } from "react-i18next";
import { tauriListSkills, tauriCreateSkill, tauriDeleteSkill } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelCreateForm, PanelEmptyState, PanelHeader, PanelInput, PanelPrimaryButton, PanelTextarea } from "./PanelPrimitives";

type SkillEntry = { name: string; description: string; source: string; content: string };

/** project 来源且名字是单层（create_skill 的名称校验拒绝 "/"）才开放编辑，
 *  builtin/global 只读查看。 */
function isEditableSkill(skill: SkillEntry): boolean {
  return skill.source === "project" && !skill.name.includes("/");
}

export function SkillsPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newContent, setNewContent] = useState("");
  // 展开查看/编辑的技能名；编辑草稿单独存
  const [expandedName, setExpandedName] = useState<string | null>(null);
  const [editingName, setEditingName] = useState<string | null>(null);
  const [editContent, setEditContent] = useState("");
  const [saving, setSaving] = useState(false);
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try { setSkills(await tauriListSkills()); }
    catch (e) { toast(formatError(e, t("error.loadFailed")), "error"); }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateSkill(newName, newDesc, newContent);
      setNewName(""); setNewDesc(""); setNewContent("");
      setShowCreate(false);
      load();
    } catch (e) {
      toast(formatError(e, t("error.createFailed")), "error");
    }
  };

  // 保存编辑：create_skill 对同名文件整包覆盖写（frontmatter 描述一并保留）
  const handleSaveEdit = async () => {
    const skill = skills.find((s) => s.name === editingName);
    if (!skill || saving) return;
    setSaving(true);
    try {
      await tauriCreateSkill(skill.name, skill.description, editContent);
      setSkills((prev) => prev.map((s) => (s.name === skill.name ? { ...s, content: editContent } : s)));
      setEditingName(null);
      toast(t("skills.saved"), "success");
    } catch (e) {
      toast(formatError(e, t("error.updateFailed")), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (name: string) => {
    if (!await confirm({ message: t("error.deleteConfirm", { name }), confirmText: t("common.delete"), danger: true })) return;
    try {
      await tauriDeleteSkill(name);
      if (expandedName === name) { setExpandedName(null); setEditingName(null); }
      load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    }
  };

  const toggleExpand = (skill: SkillEntry) => {
    if (expandedName === skill.name) {
      setExpandedName(null);
      setEditingName(null);
    } else {
      setExpandedName(skill.name);
      setEditingName(null);
      setEditContent(skill.content);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader
        icon="skills"
        title={t("skills.title")}
        action={
          <button
            onClick={() => setShowCreate(!showCreate)}
            className="h-7 rounded px-2 text-xs font-medium text-muted hover:bg-surface-3 hover:text-content"
          >
            {showCreate ? t("common.cancel") : t("skills.newBtn")}
          </button>
        }
      />

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <PanelCreateForm>
            <PanelInput value={newName} onChange={(e) => setNewName(e.target.value)} placeholder={t("skills.namePlaceholder")} />
            <PanelInput value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder={t("skills.descPlaceholder")} />
            <PanelTextarea value={newContent} onChange={(e) => setNewContent(e.target.value)} placeholder={t("skills.contentPlaceholder")} rows={4} />
            <PanelPrimaryButton onClick={handleCreate} disabled={!newName.trim()}>{t("common.create")}</PanelPrimaryButton>
          </PanelCreateForm>
        )}

        {skills.map((skill) => {
          const isExpanded = expandedName === skill.name;
          const isEditing = editingName === skill.name && isEditableSkill(skill);
          return (
            <div key={`${skill.source}/${skill.name}`} className="group rounded px-2 py-2 hover:bg-surface-2">
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => toggleExpand(skill)}
                  aria-expanded={isExpanded}
                  className="flex min-w-0 flex-1 items-center gap-2 text-left outline-none"
                >
                  <Icon name={isExpanded ? "chevronDown" : "chevronRight"} size={13} className="shrink-0 text-muted" />
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-sm text-content">{skill.name}</div>
                    <div className="truncate text-xs text-muted">{skill.description}</div>
                  </div>
                </button>
                <span
                  className="shrink-0 rounded px-1.5 py-0.5 text-xs"
                  style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}
                >
                  {t(skill.source === "global" ? "skills.sourceGlobal" : skill.source === "project" ? "skills.sourceProject" : "skills.sourceBuiltin")}
                </span>
                <Tooltip content={t("common.delete")}>
                  <button
                    onClick={() => handleDelete(skill.name)}
                    aria-label={t("skills.delete", { name: skill.name })}
                    className="shrink-0 p-1 text-muted opacity-0 hover:text-danger group-hover:opacity-100 focus-visible:opacity-100"
                  >
                    <Icon name="trash" size={13} />
                  </button>
                </Tooltip>
              </div>

              {isExpanded && (
                <div className="mt-2 space-y-2 pl-5">
                  {isEditing ? (
                    <>
                      <textarea
                        value={editContent}
                        onChange={(e) => setEditContent(e.target.value)}
                        aria-label={`${skill.name} ${t("skills.contentPlaceholder")}`}
                        className="h-56 w-full resize-none rounded border border-border bg-base px-2 py-1.5 font-mono text-xs text-content outline-none focus:border-primary"
                      />
                      <div className="flex justify-end gap-2">
                        <button
                          onClick={() => setEditingName(null)}
                          className="rounded px-2 py-1 text-xs text-muted hover:text-content"
                        >
                          {t("common.cancel")}
                        </button>
                        <button
                          onClick={handleSaveEdit}
                          disabled={saving}
                          className="rounded px-3 py-1 text-xs text-white disabled:opacity-50"
                          style={{ background: "var(--color-primary)" }}
                        >
                          {t("common.save")}
                        </button>
                      </div>
                    </>
                  ) : (
                    <>
                      <pre className="max-h-64 overflow-y-auto whitespace-pre-wrap rounded bg-base p-2 font-mono text-xs text-content-2">
                        {skill.content}
                      </pre>
                      {isEditableSkill(skill) && (
                        <button
                          onClick={() => { setEditingName(skill.name); setEditContent(skill.content); }}
                          className="rounded border border-border px-2 py-1 text-xs text-muted transition-colors hover:text-content"
                        >
                          {t("skills.edit")}
                        </button>
                      )}
                      {!isEditableSkill(skill) && (
                        <p className="text-xs text-muted/70">{t("skills.readonlyHint")}</p>
                      )}
                    </>
                  )}
                </div>
              )}
            </div>
          );
        })}

        {skills.length === 0 && !showCreate && <PanelEmptyState>{t("skills.empty")}</PanelEmptyState>}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
