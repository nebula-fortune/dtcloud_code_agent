import { useState, useEffect } from "react";
import { tauriListSkills, tauriCreateSkill, tauriDeleteSkill } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function SkillsPanel() {
  const [skills, setSkills] = useState<Array<{ name: string; description: string; source: string }>>([]);
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newContent, setNewContent] = useState("");

  const load = async () => {
    try { setSkills(await tauriListSkills()); } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateSkill(newName, newDesc, newContent);
      setNewName(""); setNewDesc(""); setNewContent("");
      setShowCreate(false);
      load();
    } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <div className="flex items-center">
          <Icon name="skills" size={16} className="text-primary" />
          <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">技能</span>
        </div>
        <button onClick={() => setShowCreate(!showCreate)} className="text-xs text-muted hover:text-content">
          {showCreate ? "取消" : "+ 新建"}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <div className="mb-4 p-3 bg-surface-2 rounded space-y-2">
            <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="技能名称"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <input value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder="描述"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
            <textarea value={newContent} onChange={(e) => setNewContent(e.target.value)} placeholder="技能内容 (Markdown)" rows={4}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary resize-none" />
            <button onClick={handleCreate} className="w-full px-3 py-1.5 text-white rounded text-sm"
              style={{ background: "var(--color-primary)" }}>
              创建
            </button>
          </div>
        )}

        {skills.map((skill) => (
          <div key={skill.name} className="flex items-center gap-2 px-3 py-2 hover:bg-surface-2 rounded group">
            <Icon name="skills" size={16} className="text-muted shrink-0" />
            <div className="flex-1 min-w-0">
              <div className="text-sm text-content truncate">{skill.name}</div>
              <div className="text-xs text-muted truncate">{skill.description}</div>
            </div>
            <span className="text-xs px-1.5 py-0.5 rounded shrink-0"
              style={{ background: "var(--color-primary-light)", color: "var(--color-primary)" }}>
              {skill.source === "global" ? "🌍" : "📦"}
            </span>
            <button onClick={async () => { await tauriDeleteSkill(skill.name); load(); }}
              className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}

        {skills.length === 0 && !showCreate && (
          <p className="text-xs text-muted text-center mt-4">暂无技能</p>
        )}
      </div>
    </div>
  );
}
