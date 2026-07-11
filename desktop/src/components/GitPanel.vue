<script setup lang="ts">
import { ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
defineEmits<{ close: [] }>();

interface Commit {
  hash: string;
  message: string;
  author: string;
  date: string;
}

const branch = ref<string>("");
const commits = ref<Commit[]>([]);
const loading = ref(false);

const loadGit = async () => {
  loading.value = true;
  try {
    const result = await invoke<{ branch: string; commits: Commit[] }>("git_info");
    branch.value = result.branch || "";
    commits.value = result.commits || [];
  } catch {
    branch.value = "";
    commits.value = [];
  }
  loading.value = false;
};

watch(
  () => props.visible,
  (v) => {
    if (v) loadGit();
  }
);

const commitMsg = ref("");
const committing = ref(false);

const commit = async () => {
  if (!commitMsg.value.trim()) return;
  committing.value = true;
  try {
    await invoke("git_commit", { message: commitMsg.value });
    commitMsg.value = "";
    await loadGit();
  } catch (e) {
    console.error("提交失败:", e);
  }
  committing.value = false;
};
</script>

<template>
  <div class="git-panel" v-show="visible">
    <div class="git-header">
      <span>📦 Git</span>
      <span class="branch" v-if="branch">🌿 {{ branch }}</span>
      <button class="refresh-btn" @click="loadGit" title="刷新">🔄</button>
      <button class="close-btn" @click="$emit('close')">✕</button>
    </div>

    <div class="git-body">
      <!-- 提交区 -->
      <div class="commit-area">
        <textarea
          v-model="commitMsg"
          placeholder="提交信息..."
          rows="2"
          @keydown.ctrl.enter="commit"
        ></textarea>
        <button class="commit-btn" @click="commit" :disabled="!commitMsg.trim() || committing">
          {{ committing ? '提交中...' : '提交' }}
        </button>
      </div>

      <!-- 历史记录 -->
      <div class="history">
        <div class="history-title">提交历史</div>
        <div class="commit-list">
          <div v-for="c in commits" :key="c.hash" class="commit-item">
            <div class="commit-hash">{{ c.hash.slice(0, 7) }}</div>
            <div class="commit-info">
              <div class="commit-msg">{{ c.message }}</div>
              <div class="commit-meta">{{ c.author }} · {{ c.date }}</div>
            </div>
          </div>
          <div v-if="commits.length === 0 && !loading" class="empty">
            没有提交记录
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.git-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.git-header {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 12px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  font-size: 12px;
  font-weight: 600;
}

.branch {
  font-family: var(--font-mono);
  color: var(--accent);
  font-size: 11px;
}

.refresh-btn { margin-left: auto; }

.refresh-btn, .close-btn {
  background: none;
  border: none;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 14px;
  padding: 2px 6px;
}

.close-btn:hover { color: var(--accent); }

.git-body {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.commit-area {
  display: flex;
  gap: 6px;
  padding: 8px;
  border-bottom: 1px solid var(--border);
}

.commit-area textarea {
  flex: 1;
  padding: 6px 10px;
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 4px;
  color: var(--text-primary);
  font-size: 12px;
  font-family: var(--font-sans);
  resize: none;
  outline: none;
}

.commit-area textarea:focus { border-color: var(--accent); }

.commit-btn {
  padding: 6px 16px;
  background: var(--accent);
  color: #fff;
  border: none;
  border-radius: 4px;
  cursor: pointer;
  font-size: 12px;
  font-weight: 600;
}

.commit-btn:hover:not(:disabled) { background: var(--accent-hover); }
.commit-btn:disabled { opacity: 0.4; cursor: not-allowed; }

.history {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.history-title {
  padding: 6px 12px;
  font-size: 11px;
  text-transform: uppercase;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border);
}

.commit-list {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0;
}

.commit-item {
  display: flex;
  gap: 8px;
  padding: 6px 12px;
  border-bottom: 1px solid rgba(42,42,90,0.3);
}

.commit-item:hover { background: rgba(255,255,255,0.03); }

.commit-hash {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--accent);
  flex-shrink: 0;
}

.commit-info { flex: 1; min-width: 0; }

.commit-msg {
  font-size: 12px;
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.commit-meta {
  font-size: 10px;
  color: var(--text-muted);
  margin-top: 2px;
}

.empty {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  color: var(--text-muted);
  font-size: 12px;
}
</style>
