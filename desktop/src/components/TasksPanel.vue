<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

interface TaskInfo {
  id: string;
  title: string;
  status: string;
  progress: number;
  created_at: number;
}

const tasks = ref<TaskInfo[]>([]);
const showCreate = ref(false);
const newTitle = ref("");
const newPrompt = ref("");
const results = ref<Record<string, string>>({});
let unlisten: (() => void) | null = null;

const load = async () => {
  try { tasks.value = await invoke<TaskInfo[]>("list_tasks"); } catch { tasks.value = []; }
};

watch(() => props.visible, (v) => { if (v) load(); });

const create = async () => {
  if (!newTitle.value.trim() || !newPrompt.value.trim()) return;
  try {
    await invoke("task_create", { title: newTitle.value, prompt: newPrompt.value });
    newTitle.value = ""; newPrompt.value = ""; showCreate.value = false;
    await load();
  } catch (e) { alert(`创建失败: ${e}`); }
};

const del = async (id: string) => {
  try { await invoke("delete_task", { id }); await load(); } catch {}
};

const startListening = async () => {
  unlisten = await listen<{ event_type: string; id: string; data?: string; title?: string; progress?: number; result?: string }>(
    "task-event",
    (event) => {
      const e = event.payload;
      switch (e.event_type) {
        case "created": load(); break;
        case "progress": {
          const t = tasks.value.find((t) => t.id === e.id);
          if (t) { t.progress = e.progress || 0; t.status = "running"; }
          break;
        }
        case "done": {
          const t = tasks.value.find((t) => t.id === e.id);
          if (t) { t.status = "done"; t.progress = 1; }
          if (e.result) results.value[e.id] = e.result;
          break;
        }
        case "error": {
          const t = tasks.value.find((t) => t.id === e.id);
          if (t) t.status = "error";
          break;
        }
      }
    }
  );
};

onMounted(() => { startListening(); if (props.visible) load(); });
onBeforeUnmount(() => { unlisten?.(); });
</script>

<template>
  <div class="tasks-panel" v-show="visible">
    <div class="tp-header">
      <span>📋 多任务并行</span>
      <button class="add-btn" @click="showCreate = !showCreate">➕</button>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="create-form" v-if="showCreate">
      <input v-model="newTitle" placeholder="任务标题" class="form-input" />
      <textarea v-model="newPrompt" placeholder="任务描述（发给 AI 的 prompt）" class="form-textarea" rows="3"></textarea>
      <button class="confirm-btn" @click="create" :disabled="!newTitle.trim() || !newPrompt.trim()">🚀 启动</button>
    </div>
    <div class="task-list">
      <div v-if="tasks.length === 0" class="empty">
        <p>没有并行任务</p>
        <p class="hint">点击 ➕ 创建并行 AI 任务</p>
      </div>
      <div v-for="t in tasks" :key="t.id" class="task-card" :class="t.status">
        <div class="tc-header">
          <span class="tc-title">{{ t.title }}</span>
          <span :class="['tc-badge', t.status]">
            {{ t.status === 'running' ? '运行中' : t.status === 'done' ? '完成' : t.status === 'error' ? '出错' : '等待' }}
          </span>
          <button class="tc-delete" @click="del(t.id)">🗑️</button>
        </div>
        <div class="tc-progress" v-if="t.status === 'running'">
          <div class="tc-progress-bar" :style="{ width: (t.progress * 100) + '%' }"></div>
        </div>
        <div class="tc-result" v-if="results[t.id]">{{ results[t.id].slice(0, 200) }}{{ results[t.id].length > 200 ? '...' : '' }}</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.tasks-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.tp-header { display: flex; align-items: center; gap: 6px; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.add-btn, .close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; padding: 2px 6px; }
.add-btn { margin-left: auto; }
.close-btn:hover { color: var(--accent); }
.create-form { display: flex; flex-direction: column; gap: 6px; padding: 10px 12px; border-bottom: 1px solid var(--border); }
.form-input { padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.form-input:focus { border-color: var(--accent); }
.form-textarea { padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; resize: vertical; }
.confirm-btn { padding: 6px 14px; background: var(--accent); color: #fff; border: none; border-radius: 4px; cursor: pointer; font-size: 12px; font-weight: 600; }
.confirm-btn:disabled { opacity: 0.4; cursor: not-allowed; }
.task-list { flex: 1; overflow-y: auto; padding: 8px 12px; }
.empty { padding: 30px; text-align: center; color: var(--text-muted); font-size: 12px; }
.empty .hint { font-size: 11px; margin-top: 4px; }
.task-card { padding: 10px 12px; margin-bottom: 6px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 6px; }
.task-card.running { border-left: 3px solid var(--accent); }
.task-card.done { border-left: 3px solid var(--success); }
.task-card.error { border-left: 3px solid #ef4444; }
.tc-header { display: flex; align-items: center; gap: 6px; }
.tc-title { font-size: 13px; font-weight: 600; color: var(--text-primary); flex: 1; }
.tc-badge { font-size: 10px; padding: 1px 6px; border-radius: 3px; font-weight: 600; }
.tc-badge.running { background: rgba(233,69,96,0.2); color: var(--accent); }
.tc-badge.done { background: rgba(74,222,128,0.2); color: var(--success); }
.tc-badge.error { background: rgba(239,68,68,0.2); color: #ef4444; }
.tc-delete { background: none; border: none; cursor: pointer; font-size: 12px; opacity: 0.5; }
.tc-delete:hover { opacity: 1; }
.tc-progress { height: 4px; background: var(--bg-tertiary); border-radius: 2px; margin-top: 6px; overflow: hidden; }
.tc-progress-bar { height: 100%; background: var(--accent); border-radius: 2px; transition: width 0.3s; }
.tc-result { margin-top: 6px; font-size: 11px; color: var(--text-muted); font-family: var(--font-mono); white-space: pre-wrap; word-break: break-word; max-height: 100px; overflow-y: auto; }
</style>
