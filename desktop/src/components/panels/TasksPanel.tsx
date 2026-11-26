import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriTaskCreate, tauriListTasks, tauriDeleteTask, onTaskEvent, isTaskEventPayload } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { ConfirmDialog } from "../common/ConfirmDialog";
import { useConfirm } from "../common/useConfirm";
import { PanelHeader, PanelPrimaryButton } from "./PanelPrimitives";

interface Task {
  id: string;
  title: string;
  status: string;
}

export function TasksPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [tasks, setTasks] = useState<Task[]>([]);
  const [newTitle, setNewTitle] = useState("");
  const [newPrompt, setNewPrompt] = useState("");
  const [creating, setCreating] = useState(false);
  const [deletingIds, setDeletingIds] = useState<Set<string>>(new Set());
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const load = async () => {
    try { setTasks(await tauriListTasks()); }
    catch (e) { toast(formatError(e, t("error.loadFailed")), "error"); }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(load);

  useEffect(() => {
    // cancelled 标志：onTaskEvent 是 Promise，若组件在 resolve 前卸载，
    // 必须保证后续拿到的 unlisten 立刻被调用，避免监听器永久残留。
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    onTaskEvent((event) => {
      // 契约：后端 emit 扁平对象 {"event_type","id","status":"running|done|error",...}
      // 负载不符合契约时记录并忽略，不用类型断言硬转（字段缺失会静默吞更新）。
      if (!isTaskEventPayload(event)) {
        console.warn("[TasksPanel] 忽略非法 task-event 负载:", event);
        return;
      }
      // 注意：map 回调参数命名避免与 i18n 的 t 同名遮蔽
      setTasks((prev) => prev.map((task) => (task.id === event.id ? { ...task, status: event.status } : task)));
    }).then((un) => {
      if (cancelled) {
        un();
      } else {
        unlisten = un;
      }
    }).catch(() => {
      // 监听注册失败：忽略，任务列表仍可通过手动刷新加载
    });
    return () => { cancelled = true; unlisten?.(); };
  }, []);

  // shared 模式（daemon 的 /daemon/bg）没有 task-event 推送：存在 running 任务
  // 时轻量轮询列表补齐终态刷新（in_process 下事件已覆盖，轮询仅作兜底兜—
  // 无 running 任务时不建定时器，空闲零开销）。
  useEffect(() => {
    if (!tasks.some((task) => task.status === "running")) return;
    const timer = window.setInterval(() => { void load(); }, 5_000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- load 每次渲染重建，
    // 依赖 tasks 即可让轮询随 running 集合变化重建
  }, [tasks]);

  const handleCreate = async () => {
    if (!newTitle.trim() || creating) return;
    setCreating(true);
    try {
      await tauriTaskCreate(newTitle, newPrompt);
      setNewTitle(""); setNewPrompt("");
      await load();
    } catch (e) {
      toast(formatError(e, t("error.createFailed")), "error");
    } finally {
      setCreating(false);
    }
  };

  const handleDelete = async (id: string) => {
    if (deletingIds.has(id)) return;
    const task = tasks.find((item) => item.id === id);
    if (!await confirm({ message: t("error.deleteConfirm", { name: task?.title ?? id }), confirmText: t("common.delete"), danger: true })) return;
    setDeletingIds((prev) => new Set(prev).add(id));
    try {
      await tauriDeleteTask(id);
      await load();
    } catch (e) {
      toast(formatError(e, t("error.deleteFailed")), "error");
    } finally {
      setDeletingIds((prev) => {
        const next = new Set(prev);
        next.delete(id);
        return next;
      });
    }
  };

  const getStatusDotClass = (status: string) => {
    switch (status) {
      case "running": return "bg-primary";
      case "done": return "bg-success";
      case "error": return "bg-danger";
      default: return "bg-muted";
    }
  };

  const getStatusLabel = (status: string) => {
    const keys: Record<string, string> = {
      queued: "tasks.status.queued",
      running: "tasks.status.running",
      done: "tasks.status.done",
      error: "tasks.status.error",
    };
    const key = keys[status];
    return key ? t(key) : status;
  };

  return (
    <div className="flex flex-col h-full">
      <PanelHeader icon="tasks" title={t("tasks.header")} />

      <div className="flex-1 overflow-y-auto p-3">
        {tasks.map((task) => (
          <div key={task.id} className="px-3 py-2 mb-2 bg-surface-2 rounded group">
            <div className="flex items-center gap-2">
              <span aria-hidden="true" className={`h-2 w-2 shrink-0 rounded-full ${getStatusDotClass(task.status)}`} />
              <span className="text-sm text-content flex-1 truncate">{task.title}</span>
              <span className="text-xs text-muted shrink-0">{getStatusLabel(task.status)}</span>
              <button onClick={() => handleDelete(task.id)}
                disabled={deletingIds.has(task.id)}
                aria-label={t("tasks.delete", { title: task.title })}
                className="opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus:opacity-100 text-muted hover:text-danger disabled:cursor-wait disabled:opacity-100 shrink-0">
                <Icon name={deletingIds.has(task.id) ? "loading" : "close"} size={14} className={deletingIds.has(task.id) ? "animate-spin" : ""} />
              </button>
            </div>
          </div>
        ))}
        {tasks.length === 0 && <p className="text-xs text-muted text-center mt-4">{t("tasks.empty")}</p>}
      </div>

      <form
        className="p-2 border-t border-border space-y-2 shrink-0"
        onSubmit={(event) => {
          event.preventDefault();
          void handleCreate();
        }}
      >
        <input value={newTitle} onChange={(e) => setNewTitle(e.target.value)} placeholder={t("tasks.titlePlaceholder")}
          aria-label={t("tasks.titlePlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
        <input value={newPrompt} onChange={(e) => setNewPrompt(e.target.value)} placeholder={t("tasks.promptPlaceholder")}
          aria-label={t("tasks.promptPlaceholder")}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary" />
        <PanelPrimaryButton type="submit" disabled={!newTitle.trim() || creating} className="!h-9">
          {creating ? t("tasks.creating") : t("tasks.createTask")}
        </PanelPrimaryButton>
      </form>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
