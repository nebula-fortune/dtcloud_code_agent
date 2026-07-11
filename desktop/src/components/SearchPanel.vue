<script setup lang="ts">
import { ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: []; "open-file": [path: string] }>();

interface SearchResult {
  file: string;
  line: number;
  column: number;
  text: string;
  before: string;
  after: string;
}

const query = ref("");
const caseSensitive = ref(false);
const regexMode = ref(false);
const results = ref<SearchResult[]>([]);
const loading = ref(false);
const projectPath = ref("");

let debounceTimer: number | null = null;

const doSearch = async () => {
  if (!query.value.trim() || !projectPath.value) {
    results.value = [];
    return;
  }
  loading.value = true;
  try {
    results.value = await invoke<SearchResult[]>("global_search", {
      rootPath: projectPath.value,
      query: query.value,
      caseSensitive: caseSensitive.value,
      regexMode: regexMode.value,
    });
  } catch {
    results.value = [];
  }
  loading.value = false;
};

watch(query, () => {
  if (debounceTimer) clearTimeout(debounceTimer);
  debounceTimer = window.setTimeout(doSearch, 300);
});

watch(
  () => props.visible,
  async (v) => {
    if (v) {
      if (!projectPath.value) {
        try {
          projectPath.value = await invoke<string>("get_project_path");
        } catch {}
      }
      setTimeout(() => {
        const input = document.querySelector(".search-input") as HTMLInputElement;
        input?.focus();
      }, 50);
    }
  }
);

const onKeydown = (e: KeyboardEvent) => {
  if (e.key === "Escape") {
    emit("close");
  }
};

const getFileIcon = (name: string): string => {
  const ext = name.split(".").pop()?.toLowerCase();
  const icons: Record<string, string> = {
    py: "🐍", rs: "🦀", js: "📜", ts: "📜", vue: "💚",
    html: "🌐", css: "🎨", json: "📋", md: "📝",
  };
  return icons[ext || ""] || "📄";
};

const highlightText = (text: string): string => {
  if (!query.value) return text;
  const q = caseSensitive.value ? query.value : query.value.toLowerCase();
  const t = caseSensitive.value ? text : text.toLowerCase();
  const idx = t.indexOf(q);
  if (idx === -1) return text;
  return (
    text.substring(0, idx) +
    '<mark style="background:rgba(233,69,96,0.3);color:#fff;padding:0 2px;border-radius:2px;">' +
    text.substring(idx, idx + query.value.length) +
    "</mark>" +
    text.substring(idx + query.value.length)
  );
};
</script>

<template>
  <div class="search-panel" v-show="visible">
    <div class="search-header">
      <span>🔍 全局搜索</span>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="search-toolbar">
      <input
        v-model="query"
        class="search-input"
        placeholder="搜索项目内容... (Esc 关闭)"
        @keydown="onKeydown"
      />
      <button class="opt-btn" :class="{ active: caseSensitive }" @click="caseSensitive = !caseSensitive; doSearch()" title="区分大小写">Aa</button>
      <button class="opt-btn" :class="{ active: regexMode }" @click="regexMode = !regexMode; doSearch()" title="正则">.*</button>
    </div>
    <div class="search-info" v-if="!loading && results.length > 0">
      {{ results.length }} 个结果
    </div>
    <div class="search-results">
      <div v-if="loading" class="loading">搜索中...</div>
      <div v-else-if="results.length === 0 && query" class="empty">没有找到匹配结果</div>
      <div
        v-for="(r, i) in results"
        :key="`${r.file}:${r.line}:${i}`"
        class="result-item"
        @click="emit('open-file', r.file)"
      >
        <div class="result-meta">
          <span class="file-icon">{{ getFileIcon(r.file) }}</span>
          <span class="file-name">{{ r.file }}</span>
          <span class="line-num">:{{ r.line }}</span>
        </div>
        <div class="result-text" v-html="highlightText(r.text)"></div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.search-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.search-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px 12px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  font-size: 12px;
  font-weight: 600;
}

.close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; }
.close-btn:hover { color: var(--accent); }

.search-toolbar {
  display: flex;
  gap: 4px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
}

.search-input {
  flex: 1;
  padding: 6px 12px;
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 6px;
  color: var(--text-primary);
  font-size: 13px;
  outline: none;
}
.search-input:focus { border-color: var(--accent); }

.opt-btn {
  width: 32px; height: 32px;
  border: 1px solid var(--border);
  background: var(--bg-secondary);
  color: var(--text-muted);
  cursor: pointer;
  border-radius: 6px;
  font-size: 12px;
  font-family: var(--font-mono);
}
.opt-btn.active { background: var(--accent); color: #fff; border-color: var(--accent); }

.search-info { padding: 4px 12px; font-size: 11px; color: var(--text-muted); border-bottom: 1px solid var(--border); }

.search-results { flex: 1; overflow-y: auto; padding: 4px 0; }

.loading, .empty { padding: 20px; text-align: center; color: var(--text-muted); font-size: 12px; }

.result-item {
  padding: 4px 12px;
  cursor: pointer;
  border-bottom: 1px solid rgba(42,42,90,0.3);
}
.result-item:hover { background: rgba(233,69,96,0.06); }

.result-meta { display: flex; align-items: center; gap: 4px; font-size: 11px; }
.file-icon { font-size: 11px; }
.file-name { color: var(--accent); font-family: var(--font-mono); }
.line-num { color: var(--text-muted); }

.result-text {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  margin-top: 2px;
  padding-left: 20px;
}
</style>
