<script setup lang="ts">
import { ref, computed, watch, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";

interface FileNode {
  name: string;
  path: string;
  is_dir: boolean;
}

interface SelectedContext {
  path: string;
  name: string;
}

const props = defineProps<{
  visible: boolean;
  projectPath: string;
  selected: SelectedContext[];
}>();

const emit = defineEmits<{
  "select": [item: SelectedContext];
  "close": [];
}>();

const search = ref("");
const results = ref<FileNode[]>([]);
const loading = ref(false);
const selectedIndex = ref(0);
const listRef = ref<HTMLElement | null>(null);

const filteredResults = computed(() => {
  if (!search.value) return results.value.slice(0, 50);
  const q = search.value.toLowerCase();
  return results.value
    .filter((f) => f.name.toLowerCase().includes(q) || f.path.toLowerCase().includes(q))
    .slice(0, 50);
});

// 搜索项目文件
const searchFiles = async () => {
  if (!props.projectPath) {
    results.value = [];
    return;
  }
  loading.value = true;
  try {
    results.value = await invoke<FileNode[]>("search_files", {
      rootPath: props.projectPath,
      query: search.value,
    });
  } catch {
    results.value = [];
  }
  loading.value = false;
  selectedIndex.value = 0;
};

// 防抖搜索
let debounceTimer: number | null = null;
watch(search, () => {
  if (debounceTimer) clearTimeout(debounceTimer);
  debounceTimer = window.setTimeout(searchFiles, 200);
});

watch(
  () => props.visible,
  (v) => {
    if (v) {
      search.value = "";
      searchFiles();
      nextTick(() => {
        const input = document.querySelector(".context-search-input") as HTMLInputElement;
        input?.focus();
      });
    }
  }
);

const selectItem = (item: FileNode) => {
  if (item.is_dir) return;
  emit("select", { path: item.path, name: item.name });
  emit("close");
};

const onKeydown = (e: KeyboardEvent) => {
  if (e.key === "ArrowDown") {
    e.preventDefault();
    selectedIndex.value = Math.min(selectedIndex.value + 1, filteredResults.value.length - 1);
    scrollToSelected();
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    selectedIndex.value = Math.max(selectedIndex.value - 1, 0);
    scrollToSelected();
  } else if (e.key === "Enter") {
    e.preventDefault();
    const item = filteredResults.value[selectedIndex.value];
    if (item) selectItem(item);
  } else if (e.key === "Escape") {
    e.preventDefault();
    emit("close");
  }
};

const scrollToSelected = () => {
  nextTick(() => {
    const el = listRef.value?.children[selectedIndex.value] as HTMLElement;
    el?.scrollIntoView({ block: "nearest" });
  });
};

const getFileIcon = (name: string): string => {
  const ext = name.split(".").pop()?.toLowerCase();
  const icons: Record<string, string> = {
    py: "🐍", rs: "🦀", js: "📜", ts: "📜", vue: "💚",
    html: "🌐", css: "🎨", json: "📋", md: "📝", xml: "📄",
    toml: "⚙️", yaml: "⚙️", yml: "⚙️", sh: "💻",
  };
  return icons[ext || ""] || "📄";
};
</script>

<template>
  <div class="context-picker" v-show="visible">
    <div class="picker-header">
      <span class="picker-title">📎 添加上下文</span>
      <button class="close-btn" @click="$emit('close')">✕</button>
    </div>
    <div class="picker-search">
      <input
        v-model="search"
        class="context-search-input"
        placeholder="搜索文件名或路径..."
        @keydown="onKeydown"
      />
      <span class="search-hint">↑↓ 选择 · Enter 确认 · Esc 取消</span>
    </div>
    <div ref="listRef" class="picker-list">
      <div v-if="loading" class="loading">搜索中...</div>
      <div v-else-if="filteredResults.length === 0" class="empty">没有找到文件</div>
      <div
        v-for="(item, i) in filteredResults"
        :key="item.path"
        :class="['picker-item', { selected: i === selectedIndex, dir: item.is_dir }]"
        @click="selectItem(item)"
        @mouseenter="selectedIndex = i"
      >
        <span class="item-icon">{{ getFileIcon(item.name) }}</span>
        <span class="item-name">{{ item.name }}</span>
        <span class="item-path">{{ item.path.replace(projectPath, '.') }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.context-picker {
  position: absolute;
  bottom: 100%;
  left: 0;
  right: 0;
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 8px;
  max-height: 320px;
  display: flex;
  flex-direction: column;
  z-index: 100;
  box-shadow: 0 -4px 16px rgba(0, 0, 0, 0.3);
}

.picker-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 12px;
  border-bottom: 1px solid var(--border);
  font-size: 12px;
  font-weight: 600;
}

.picker-title { color: var(--text-primary); }

.close-btn {
  background: none; border: none; color: var(--text-muted);
  cursor: pointer; font-size: 14px;
}
.close-btn:hover { color: var(--accent); }

.picker-search {
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
  position: relative;
}

.context-search-input {
  width: 100%;
  padding: 6px 10px;
  background: var(--bg-primary);
  border: 1px solid var(--border);
  border-radius: 6px;
  color: var(--text-primary);
  font-size: 13px;
  outline: none;
}

.context-search-input:focus { border-color: var(--accent); }

.search-hint {
  display: block;
  margin-top: 4px;
  font-size: 10px;
  color: var(--text-muted);
}

.picker-list {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0;
}

.loading, .empty {
  padding: 20px;
  text-align: center;
  color: var(--text-muted);
  font-size: 12px;
}

.picker-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 12px;
  cursor: pointer;
  font-size: 12px;
}

.picker-item.selected {
  background: rgba(233, 69, 96, 0.12);
}

.picker-item.dir {
  opacity: 0.6;
  cursor: default;
}

.item-icon { font-size: 12px; flex-shrink: 0; }

.item-name {
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.item-path {
  margin-left: auto;
  color: var(--text-muted);
  font-size: 10px;
  font-family: var(--font-mono);
  white-space: nowrap;
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
