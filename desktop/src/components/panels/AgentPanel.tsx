import { useState, useEffect } from "react";
import { tauriListAgents, tauriCreateAgent, tauriDeleteAgent, tauriListSubagents } from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function AgentPanel() {
  const [agents, setAgents] = useState<Array<{ name: string; description: string; model?: string; builtin: boolean }>>([]);
  const [, setSubagents] = useState<Array<Record<string, unknown>>>([]);
  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newPrompt, setNewPrompt] = useState("");
  const [newModel, setNewModel] = useState("");

  const load = async () => {
    try {
      setAgents(await tauriListAgents());
      setSubagents(await tauriListSubagents());
    } catch {}
  };

  useEffect(() => { load(); }, []);

  const handleCreate = async () => {
    if (!newName.trim()) return;
    try {
      await tauriCreateAgent(newName, newDesc, newPrompt, newModel || undefined);
      setNewName(""); setNewDesc(""); setNewPrompt(""); setNewModel("");
      setShowCreate(false);
      load();
    } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center justify-between px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <div className="flex items-center">
          <Icon name="agent" size={16} className="text-primary" />
          <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">Agent</span>
        </div>
        <button onClick={() => setShowCreate(!showCreate)} className="text-xs text-muted hover:text-content">
          {showCreate ? "取消" : "+ 新建"}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {showCreate && (
          <div className="mb-4 p-3 bg-surface-2 rounded space-y-2">
            <input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="Agent 名称"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <input value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder="描述"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <input value={newModel} onChange={(e) => setNewModel(e.target.value)} placeholder="模型 (可选)"
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <textarea value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder="System Prompt" rows={4}
              className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-none" />
            <button onClick={handleCreate} className="w-full px-3 py-1.5 text-white rounded text-sm"
              style={{ background: "var(--color-primary)" }}>
              创建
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
              <span className="text-xs px-1.5 py-0.5 rounded shrink-0" style={{ background: "var(--bg-tertiary)", color: "var(--text-muted)" }}>内置</span>
            ) : (
              <button onClick={async () => { await tauriDeleteAgent(agent.name); load(); }}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}
