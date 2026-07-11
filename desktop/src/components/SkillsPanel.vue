<script setup lang="ts">
import { ref, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

interface SkillInfo {
  name: string;
  description: string;
  namespace: string;
  source: string;
  content: string;
}

const skills = ref<SkillInfo[]>([]);
const loading = ref(false);
const showCreate = ref(false);
const newSkill = ref({ name: "", description: "", content: "" });
const selectedSkill = ref<SkillInfo | null>(null);

const loadSkills = async () => {
  loading.value = true;
  try {
    skills.value = await invoke<SkillInfo[]>("list_skills");
  } catch {
    skills.value = [];
  }
  loading.value = false;
};

watch(() => props.visible, (v) => { if (v) loadSkills(); });

const createSkill = async () => {
  if (!newSkill.value.name.trim()) return;
  try {
    await invoke("create_skill", {
      name: newSkill.value.name,
      description: newSkill.value.description || "自定义技能",
      content: newSkill.value.content || "Describe the skill workflow here.",
    });
    newSkill.value = { name: "", description: "", content: "" };
    showCreate.value = false;
    await loadSkills();
  } catch (e) { alert(`创建失败: ${e}`); }
};

const deleteSkill = async (name: string) => {
  if (!confirm(`确定删除技能 "${name}"？`)) return;
  try {
    await invoke("delete_skill", { name });
    selectedSkill.value = null;
    await loadSkills();
  } catch (e) { alert(`删除失败: ${e}`); }
};

const getSkillIcon = (source: string): string => source === "global" ? "🌍" : "📦";

onMounted(() => { if (props.visible) loadSkills(); });
</script>

<template>
  <div class="skill-panel" v-show="visible">
    <div class="sp-header">
      <span>⚡ Skills 技能</span>
      <button class="add-btn" @click="showCreate = !showCreate">➕</button>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>

    <div class="create-form" v-if="showCreate">
      <input v-model="newSkill.name" placeholder="技能名称" class="form-input" />
      <input v-model="newSkill.description" placeholder="描述" class="form-input" />
      <textarea v-model="newSkill.content" placeholder="技能内容（Markdown）" class="form-textarea" rows="4"></textarea>
      <div class="form-actions">
        <button class="confirm-btn" @click="createSkill">✅ 创建</button>
        <button class="cancel-btn" @click="showCreate = false">取消</button>
      </div>
    </div>

    <div class="sp-body">
      <div class="skill-list" v-if="!selectedSkill">
        <div v-if="loading" class="loading">加载中...</div>
        <div v-else-if="skills.length === 0" class="empty">没有技能</div>
        <div v-for="s in skills" :key="s.name" class="skill-card" @click="selectedSkill = s">
          <span class="sc-icon">{{ getSkillIcon(s.source) }}</span>
          <div class="sc-info">
            <span class="sc-name">{{ s.name }}</span>
            <span class="sc-desc">{{ s.description }}</span>
          </div>
          <span class="sc-source" :class="s.source">{{ s.source === 'global' ? '全局' : '项目' }}</span>
        </div>
      </div>

      <div class="skill-detail" v-else>
        <div class="sd-header">
          <span class="sd-name">{{ selectedSkill.name }}</span>
          <button class="sd-back" @click="selectedSkill = null">← 返回</button>
          <button class="sd-delete" v-if="selectedSkill.source === 'project'" @click="deleteSkill(selectedSkill.name)">🗑️</button>
        </div>
        <pre class="sd-content">{{ selectedSkill.content }}</pre>
      </div>
    </div>
  </div>
</template>

<style scoped>
.skill-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }

.sp-header {
  display: flex; align-items: center; gap: 6px;
  padding: 4px 12px; background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600;
}

.add-btn, .close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; padding: 2px 6px; }
.add-btn { margin-left: auto; }
.close-btn:hover { color: var(--accent); }

.create-form { padding: 10px 12px; border-bottom: 1px solid var(--border); display: flex; flex-direction: column; gap: 6px; }
.form-input { padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.form-input:focus { border-color: var(--accent); }
.form-textarea { padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; resize: vertical; }
.form-actions { display: flex; gap: 6px; }
.confirm-btn { padding: 4px 14px; border: none; border-radius: 4px; cursor: pointer; font-size: 12px; background: var(--success); color: #fff; }
.cancel-btn { padding: 4px 14px; border: none; border-radius: 4px; cursor: pointer; font-size: 12px; background: var(--bg-tertiary); color: var(--text-muted); }

.sp-body { flex: 1; overflow-y: auto; padding: 8px 12px; }

.loading, .empty { padding: 20px; text-align: center; color: var(--text-muted); font-size: 12px; }

.skill-card {
  display: flex; align-items: center; gap: 8px;
  padding: 8px 10px; margin-bottom: 4px;
  background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 6px; cursor: pointer;
}
.skill-card:hover { border-color: var(--accent); }

.sc-icon { font-size: 16px; }
.sc-info { flex: 1; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.sc-name { font-size: 13px; color: var(--text-primary); font-weight: 600; }
.sc-desc { font-size: 11px; color: var(--text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.sc-source { font-size: 9px; padding: 1px 5px; border-radius: 3px; font-weight: 600; }
.sc-source.global { background: rgba(96,165,250,0.2); color: #60a5fa; }
.sc-source.project { background: rgba(74,222,128,0.2); color: #4ade80; }

.skill-detail { }
.sd-header { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
.sd-name { font-size: 14px; font-weight: 700; color: var(--text-primary); }
.sd-back, .sd-delete { background: none; border: none; cursor: pointer; font-size: 13px; color: var(--text-muted); padding: 2px 6px; }
.sd-back { margin-left: auto; }
.sd-back:hover { color: var(--accent); }
.sd-delete:hover { opacity: 1; }

.sd-content {
  background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 6px; padding: 12px; font-size: 12px; white-space: pre-wrap; word-break: break-word;
  font-family: var(--font-mono); color: var(--text-primary);
}
</style>
