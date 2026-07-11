<script setup lang="ts">
import { ref, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

interface MemoryEntry { key: string; value: string; }

const memories = ref<MemoryEntry[]>([]);
const loading = ref(false);
const newKey = ref("");
const newValue = ref("");
const search = ref("");

const load = async () => {
  loading.value = true;
  try { memories.value = await invoke<MemoryEntry[]>("list_memories"); } catch { memories.value = []; }
  loading.value = false;
};

watch(() => props.visible, (v) => { if (v) load(); });

const add = async () => {
  if (!newKey.value.trim()) return;
  try {
    await invoke("set_memory", { key: newKey.value, value: newValue.value });
    newKey.value = ""; newValue.value = ""; await load();
  } catch (e) { alert(`保存失败: ${e}`); }
};

const del = async (key: string) => {
  if (!confirm(`确定删除记忆 "${key}"？`)) return;
  try { await invoke("delete_memory", { key }); await load(); } catch (e) { alert(`删除失败: ${e}`); }
};

const filtered = () => {
  if (!search.value) return memories.value;
  const q = search.value.toLowerCase();
  return memories.value.filter(m => m.key.toLowerCase().includes(q) || m.value.toLowerCase().includes(q));
};

onMounted(() => { if (props.visible) load(); });
</script>

<template>
  <div class="mem-panel" v-show="visible">
    <div class="mp-header">
      <span>🧠 Memories 记忆</span>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="mp-add">
      <input v-model="newKey" placeholder="键（如：项目偏好）" class="add-key" />
      <input v-model="newValue" placeholder="值（如：使用 4 空格缩进）" class="add-value" @keydown.enter="add" />
      <button class="add-btn" @click="add">➕</button>
    </div>
    <input v-model="search" placeholder="搜索记忆..." class="search-input" />
    <div class="mp-list">
      <div v-if="loading" class="loading">加载中...</div>
      <div v-else-if="filtered().length === 0" class="empty">没有记忆</div>
      <div v-for="m in filtered()" :key="m.key" class="mem-card">
        <div class="mc-key">{{ m.key }}</div>
        <div class="mc-value">{{ m.value }}</div>
        <button class="mc-delete" @click="del(m.key)">🗑️</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.mem-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.mp-header { display: flex; align-items: center; justify-content: space-between; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; }
.close-btn:hover { color: var(--accent); }
.mp-add { display: flex; gap: 4px; padding: 8px 12px; border-bottom: 1px solid var(--border); }
.add-key, .add-value { flex: 1; padding: 4px 8px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.add-key:focus, .add-value:focus { border-color: var(--accent); }
.add-btn { background: var(--accent); border: none; color: #fff; border-radius: 4px; cursor: pointer; font-size: 13px; padding: 4px 10px; }
.search-input { margin: 8px 12px 4px; padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.mp-list { flex: 1; overflow-y: auto; padding: 4px 12px; }
.loading, .empty { padding: 20px; text-align: center; color: var(--text-muted); font-size: 12px; }
.mem-card { display: flex; align-items: flex-start; gap: 6px; padding: 8px 10px; margin-bottom: 4px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 6px; flex-wrap: wrap; }
.mc-key { font-size: 13px; font-weight: 700; color: var(--accent); min-width: 80px; }
.mc-value { font-size: 12px; color: var(--text-primary); flex: 1; }
.mc-delete { background: none; border: none; cursor: pointer; font-size: 12px; opacity: 0.5; }
.mc-delete:hover { opacity: 1; }
</style>
