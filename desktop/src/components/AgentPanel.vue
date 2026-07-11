<script setup lang="ts">
import { ref, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

interface AgentInfo {
  name: string;
  description: string;
  model: string | null;
  provider: string | null;
  system_prompt: string;
  is_builtin: boolean;
  is_subagent: boolean;
}

const agents = ref<AgentInfo[]>([]);
const loading = ref(false);
const showCreate = ref(false);
const newAgent = ref({ name: "", description: "", system_prompt: "", model: "" });

const loadAgents = async () => {
  loading.value = true;
  try {
    agents.value = await invoke<AgentInfo[]>("list_agents");
  } catch {
    agents.value = [];
  }
  loading.value = false;
};

watch(() => props.visible, (v) => { if (v) loadAgents(); });

const createAgent = async () => {
  if (!newAgent.value.name.trim()) return;
  try {
    await invoke("create_agent", {
      name: newAgent.value.name,
      description: newAgent.value.description || "自定义 Agent",
      systemPrompt: newAgent.value.system_prompt || "You are a helpful assistant.",
      model: newAgent.value.model || null,
    });
    newAgent.value = { name: "", description: "", system_prompt: "", model: "" };
    showCreate.value = false;
    await loadAgents();
  } catch (e) {
    alert(`创建失败: ${e}`);
  }
};

const deleteAgent = async (name: string) => {
  if (!confirm(`确定删除 Agent "${name}"？`)) return;
  try {
    await invoke("delete_agent", { name });
    await loadAgents();
  } catch (e) {
    alert(`删除失败: ${e}`);
  }
};

const getAgentIcon = (a: AgentInfo): string => {
  if (a.name === "build") return "🔨";
  if (a.name === "plan") return "📋";
  if (a.name === "general") return "💬";
  if (a.name === "explore") return "🔍";
  if (a.is_subagent) return "🤖";
  return "⚡";
};

onMounted(() => { if (props.visible) loadAgents(); });
</script>

<template>
  <div class="agent-panel" v-show="visible">
    <div class="ap-header">
      <span>🤖 Agent 管理</span>
      <button class="add-btn" @click="showCreate = !showCreate" title="新建">➕</button>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>

    <!-- 创建表单 -->
    <div class="create-form" v-if="showCreate">
      <input v-model="newAgent.name" placeholder="Agent 名称" class="form-input" />
      <input v-model="newAgent.description" placeholder="描述" class="form-input" />
      <input v-model="newAgent.model" placeholder="模型（可选）" class="form-input" />
      <textarea v-model="newAgent.system_prompt" placeholder="系统提示词" class="form-textarea" rows="3"></textarea>
      <div class="form-actions">
        <button class="confirm-btn" @click="createAgent">✅ 创建</button>
        <button class="cancel-btn" @click="showCreate = false">取消</button>
      </div>
    </div>

    <!-- Agent 列表 -->
    <div class="agent-list">
      <div v-if="loading" class="loading">加载中...</div>
      <div v-else-if="agents.length === 0" class="empty">没有 Agent</div>
      <div v-for="a in agents" :key="a.name" class="agent-card">
        <div class="ac-header">
          <span class="ac-icon">{{ getAgentIcon(a) }}</span>
          <span class="ac-name">{{ a.name }}</span>
          <span class="ac-badge builtin" v-if="a.is_builtin">内置</span>
          <span class="ac-badge subagent" v-if="a.is_subagent">子Agent</span>
          <span class="ac-badge custom" v-if="!a.is_builtin">自定义</span>
          <button class="ac-delete" v-if="!a.is_builtin" @click="deleteAgent(a.name)">🗑️</button>
        </div>
        <p class="ac-desc">{{ a.description }}</p>
        <div class="ac-meta" v-if="a.model || a.provider">
          <span v-if="a.model" class="meta-item">🧠 {{ a.model }}</span>
          <span v-if="a.provider" class="meta-item">🔌 {{ a.provider }}</span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.agent-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }

.ap-header {
  display: flex; align-items: center; gap: 6px;
  padding: 4px 12px; background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600;
}

.add-btn, .close-btn {
  background: none; border: none; color: var(--text-muted);
  cursor: pointer; font-size: 14px; padding: 2px 6px;
}
.add-btn { margin-left: auto; }
.close-btn:hover { color: var(--accent); }

.create-form {
  padding: 10px 12px; border-bottom: 1px solid var(--border);
  display: flex; flex-direction: column; gap: 6px;
}

.form-input {
  padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none;
}
.form-input:focus { border-color: var(--accent); }

.form-textarea {
  padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; resize: vertical;
}

.form-actions { display: flex; gap: 6px; }
.confirm-btn, .cancel-btn {
  padding: 4px 14px; border: none; border-radius: 4px; cursor: pointer; font-size: 12px;
}
.confirm-btn { background: var(--success); color: #fff; }
.cancel-btn { background: var(--bg-tertiary); color: var(--text-muted); }

.agent-list { flex: 1; overflow-y: auto; padding: 8px 12px; }

.loading, .empty { padding: 20px; text-align: center; color: var(--text-muted); font-size: 12px; }

.agent-card {
  padding: 8px 10px; margin-bottom: 6px;
  background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 6px;
}

.ac-header { display: flex; align-items: center; gap: 5px; }

.ac-icon { font-size: 14px; }
.ac-name { font-size: 13px; font-weight: 600; color: var(--text-primary); }

.ac-badge {
  font-size: 9px; padding: 1px 5px; border-radius: 3px; font-weight: 600;
}
.ac-badge.builtin { background: rgba(96,165,250,0.2); color: #60a5fa; }
.ac-badge.subagent { background: rgba(168,85,247,0.2); color: #a855f7; }
.ac-badge.custom { background: rgba(74,222,128,0.2); color: #4ade80; }

.ac-delete {
  margin-left: auto; background: none; border: none; cursor: pointer;
  font-size: 12px; opacity: 0.5;
}
.ac-delete:hover { opacity: 1; }

.ac-desc { font-size: 11px; color: var(--text-muted); margin-top: 4px; }

.ac-meta { display: flex; gap: 8px; margin-top: 4px; }
.meta-item { font-size: 10px; color: var(--text-muted); font-family: var(--font-mono); }
</style>
