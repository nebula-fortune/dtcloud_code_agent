<script setup lang="ts">
import { ref, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

interface RuleFile { name: string; path: string; source: string; content: string; }

const rules = ref<RuleFile[]>([]);
const loading = ref(false);
const selected = ref<RuleFile | null>(null);
const editContent = ref("");
const showCreate = ref(false);
const newName = ref("");

const load = async () => {
  loading.value = true;
  try { rules.value = await invoke<RuleFile[]>("list_rules"); } catch { rules.value = []; }
  loading.value = false;
};

watch(() => props.visible, (v) => { if (v) load(); });

const select = (r: RuleFile) => { selected.value = r; editContent.value = r.content; };
const back = () => { selected.value = null; };
const save = async () => {
  if (!selected.value) return;
  try {
    await invoke("save_rule", { path: selected.value.path, content: editContent.value });
    selected.value.content = editContent.value;
    alert("✅ 已保存");
  } catch (e) { alert(`保存失败: ${e}`); }
};
const createRule = async () => {
  if (!newName.value.trim()) return;
  try {
    await invoke("create_rule", { name: newName.value, content: "# 项目规则\n\n在此编写规则内容...\n" });
    newName.value = ""; showCreate.value = false; await load();
  } catch (e) { alert(`创建失败: ${e}`); }
};
const del = async (r: RuleFile) => {
  if (r.source === "global") { alert("不能删除全局规则"); return; }
  if (!confirm(`确定删除 ${r.name}？`)) return;
  try { await invoke("delete_rule", { path: r.path }); selected.value = null; await load(); } catch (e) { alert(`删除失败: ${e}`); }
};

onMounted(() => { if (props.visible) load(); });
</script>

<template>
  <div class="rules-panel" v-show="visible">
    <div class="rp-header">
      <span>📋 Rules 规则</span>
      <button class="add-btn" @click="showCreate = !showCreate">➕</button>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="create-form" v-if="showCreate">
      <input v-model="newName" placeholder="规则文件名（如 .cursorrules）" class="form-input" @keydown.enter="createRule" />
      <button class="confirm-btn" @click="createRule">创建</button>
    </div>
    <div class="rp-body">
      <div v-if="!selected">
        <div v-if="loading" class="loading">加载中...</div>
        <div v-else-if="rules.length === 0" class="empty">没有规则文件</div>
        <div v-for="r in rules" :key="r.path" class="rule-card" @click="select(r)">
          <span class="rc-icon">{{ r.source === 'global' ? '🌍' : '📦' }}</span>
          <div class="rc-info"><span class="rc-name">{{ r.name }}</span><span class="rc-path">{{ r.path }}</span></div>
          <span class="rc-badge" :class="r.source">{{ r.source === 'global' ? '全局' : '项目' }}</span>
        </div>
      </div>
      <div v-else class="rule-edit">
        <div class="re-header">
          <span class="re-name">{{ selected.name }}</span>
          <button class="re-back" @click="back">← 返回</button>
          <button class="re-save" @click="save">💾 保存</button>
          <button class="re-delete" v-if="selected.source === 'project'" @click="del(selected)">🗑️</button>
        </div>
        <textarea v-model="editContent" class="re-editor" />
      </div>
    </div>
  </div>
</template>

<style scoped>
.rules-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.rp-header { display: flex; align-items: center; gap: 6px; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.add-btn, .close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; padding: 2px 6px; }
.add-btn { margin-left: auto; }
.close-btn:hover { color: var(--accent); }
.create-form { display: flex; gap: 6px; padding: 8px 12px; border-bottom: 1px solid var(--border); }
.form-input { flex: 1; padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.confirm-btn { padding: 4px 14px; background: var(--success); color: #fff; border: none; border-radius: 4px; cursor: pointer; font-size: 12px; }
.rp-body { flex: 1; overflow-y: auto; padding: 8px 12px; }
.loading, .empty { padding: 20px; text-align: center; color: var(--text-muted); font-size: 12px; }
.rule-card { display: flex; align-items: center; gap: 8px; padding: 8px 10px; margin-bottom: 4px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 6px; cursor: pointer; }
.rule-card:hover { border-color: var(--accent); }
.rc-icon { font-size: 16px; }
.rc-info { flex: 1; display: flex; flex-direction: column; gap: 2px; }
.rc-name { font-size: 13px; color: var(--text-primary); font-weight: 600; }
.rc-path { font-size: 10px; color: var(--text-muted); font-family: var(--font-mono); }
.rc-badge { font-size: 9px; padding: 1px 5px; border-radius: 3px; }
.rc-badge.global { background: rgba(96,165,250,0.2); color: #60a5fa; }
.rc-badge.project { background: rgba(74,222,128,0.2); color: #4ade80; }
.rule-edit { display: flex; flex-direction: column; height: 100%; }
.re-header { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
.re-name { font-size: 14px; font-weight: 700; color: var(--text-primary); }
.re-back { margin-left: auto; background: none; border: none; cursor: pointer; color: var(--text-muted); font-size: 13px; }
.re-back:hover { color: var(--accent); }
.re-save { background: var(--accent); color: #fff; border: none; border-radius: 4px; cursor: pointer; font-size: 12px; padding: 3px 10px; }
.re-delete { background: none; border: none; cursor: pointer; font-size: 13px; opacity: 0.5; }
.re-editor { flex: 1; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 6px; color: var(--text-primary); font-family: var(--font-mono); font-size: 12px; padding: 12px; resize: none; outline: none; line-height: 1.6; }
</style>
