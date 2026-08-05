import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriTaskCreate, tauriListTasks, tauriDeleteTask, onTaskEvent } from "../../lib/tauri";
import { Icon } from "../common/Icons";

interface Task {
  id: string;
  title: string;
  status: string;
}

export function TasksPanel() {
  const { t } = useTranslation();
  const [tasks, setTasks] = useState<Task[]>([]);
  const [newTitle, setNewTitle] = useState("");
  const [newPrompt, setNewPrompt] = useState("");
  const unlistenRef = useRef<(() => void) | null>(null);

  const load = async () => {
    try { setTasks(await tauriListTasks()); } catch {}
  };

  useEffect(() => {
    load();
    const setup = async () => {
      const unlisten = await onTaskEvent((data) => {
        setTasks((prev) => prev.map((t) => (t.id === data.id ? { ...t, status: data.status } : t)));
      });
      unlistenRef.current = unlisten;
    };
    setup();
    return () => { if (unlistenRef.current) unlistenRef.current(); };
  }, []);

  const handleCreate = async () => {
    if (!newTitle.trim()) return;
    try {
      await tauriTaskCreate(newTitle, newPrompt);
      setNewTitle(""); setNewPrompt("");
      load();
    } catch {}
  };

  const getStatusColor = (status: string) => {
    switch (status) {
      case "running": return "var(--color-primary)";
      case "done": return "var(--color-success)";
      case "error": return "var(--color-danger)";
      default: return "var(--text-muted)";
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="tasks" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("tasks.header")}</span>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {tasks.map((task) => (
          <div key={task.id} className="px-3 py-2 mb-2 bg-surface-2 rounded group">
            <div className="flex items-center gap-2">
              <span className="w-2 h-2 rounded-full shrink-0" style={{ background: getStatusColor(task.status) }} />
              <span className="text-sm text-content flex-1 truncate">{task.title}</span>
              <span className="text-xs text-muted shrink-0">{task.status}</span>
              <button onClick={async () => { await tauriDeleteTask(task.id); load(); }}
                className="opacity-0 group-hover:opacity-100 text-muted hover:text-danger shrink-0">
                <Icon name="close" size={14} />
              </button>
            </div>
          </div>
        ))}
        {tasks.length === 0 && <p className="text-xs text-muted text-center mt-4">{t("tasks.empty")}</p>}
      </div>

      <div className="p-2 border-t border-border space-y-2 shrink-0">
        <input value={newTitle} onChange={(e) => setNewTitle(e.target.value)} placeholder={t("tasks.titlePlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
        <input value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder={t("tasks.promptPlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
        <button onClick={handleCreate} className="w-full px-3 py-1.5 text-white rounded text-sm"
          style={{ background: "var(--color-primary)" }}>
          {t("tasks.createTask")}
        </button>
      </div>
    </div>
  );
}
