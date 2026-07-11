<script setup lang="ts">
import { ref, computed, watch, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean; mode: "file" | "command" }>();
const emit = defineEmits<{
  close: [];
  "open-file": [path: string];
  "run-command": [command: string];
}>();

interface PaletteItem {
  id: string;
  label: string;
  detail: string;
  icon: string;
  action: string;
  data?: string;
}

const query = ref("");
const selectedIndex = ref(0);
const listRef = ref<HTMLElement | null>(null);

// 命令列表
const commands: PaletteItem[] = [
  { id: "cmd-save", label: "保存文件", detail: "Ctrl+S", icon: "💾", action: "save" },
  { id: "cmd-search", label: "全局搜索", detail: "在项目中搜索内容", icon: "🔍", action: "panel", data: "search" },
  { id: "cmd-terminal", label: "打开终端", detail: "集成终端", icon: "💻", action: "panel", data: "terminal" },
  { id: "cmd-git", label: "Git 面板", detail: "提交 / 历史", icon: "📦", action: "panel", data: "git" },
  { id: "cmd-diff", label: "代码变更", detail: "查看 diff", icon: "🔀", action: "panel", data: "diff" },
  { id: "cmd-review", label: "代码审查", detail: "AI 审查 diff", icon: "🔍", action: "panel", data: "review" },
  { id: "cmd-solo", label: "SOLO 模式", detail: "AI 自动规划执行", icon: "🚀", action: "panel", data: "solo" },
  { id: "cmd-browser", label: "内置浏览器", detail: "打开浏览器", icon: "🌐", action: "panel", data: "browser" },
  { id: "cmd-chat", label: "AI 聊天", detail: "打开 AI 面板", icon: "🤖", action: "panel", data: "chat" },
];

// 文件列表
const files = ref<{ name: string; path: string }[]>([]);

const loadFiles = async () => {
  try {
    const projectPath = await invoke<string>("get_project_path");
    const result = await invoke<{ name: string; path: string; is_dir: boolean }[]>(
      "search_files",
      { rootPath: projectPath, query: "" }
    );
    files.value = result
      .filter((f) => !f.is_dir)
      .map((f) => ({ name: f.name, path: f.path }));
  } catch {
    files.value = [];
  }
};

const items = computed<PaletteItem[]>(() => {
  if (props.mode === "command") {
    if (!query.value) return commands;
    const q = query.value.toLowerCase();
    return commands.filter(
      (c) => c.label.toLowerCase().includes(q) || c.detail.toLowerCase().includes(q)
    );
  } else {
    // 文件模式
    if (!query.value) return files.value.slice(0, 50).map((f) => ({
      id: f.path,
      label: f.name,
      detail: f.path,
      icon: "📄",
      action: "open",
      data: f.path,
    }));
    const q = query.value.toLowerCase();
    return files.value
      .filter((f) => f.name.toLowerCase().includes(q) || f.path.toLowerCase().includes(q))
      .slice(0, 50)
      .map((f) => ({
        id: f.path,
        label: f.name,
        detail: f.path,
        icon: "📄",
        action: "open",
        data: f.path,
      }));
  }
});

const onKeydown = (e: KeyboardEvent) => {
  if (e.key === "ArrowDown") {
    e.preventDefault();
    selectedIndex.value = Math.min(selectedIndex.value + 1, items.value.length - 1);
    scrollToSelected();
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    selectedIndex.value = Math.max(selectedIndex.value - 1, 0);
    scrollToSelected();
  } else if (e.key === "Enter") {
    e.preventDefault();
    selectItem();
  } else if (e.key === "Escape") {
    e.preventDefault();
    emit("close");
  }
};

const selectItem = () => {
  const item = items.value[selectedIndex.value];
  if (!item) return;
  if (item.action === "open" && item.data) {
    emit("open-file", item.data);
  } else if (item.action === "panel" && item.data) {
    emit("run-command", item.data);
  } else if (item.action === "save") {
    emit("run-command", "save");
  }
  emit("close");
};

const scrollToSelected = () => {
  nextTick(() => {
    const el = listRef.value?.children[selectedIndex.value] as HTMLElement;
    el?.scrollIntoView({ block: "nearest" });
  });
};

watch(
  () => props.visible,
  (v) => {
    if (v) {
      query.value = "";
      selectedIndex.value = 0;
      if (props.mode === "file") {
        loadFiles();
      }
      nextTick(() => {
        const input = document.querySelector(".palette-input") as HTMLInputElement;
        input?.focus();
      });
    }
  }
);

watch(query, () => {
  selectedIndex.value = 0;
});
</script>

<template>
  <div class="palette-overlay" v-show="visible" @click="emit('close')">
    <div class="palette-dialog" @click.stop>
      <div class="palette-header">
        <span class="palette-title">
          {{ mode === "file" ? "📂 跳转到文件" : "⌨️ 执行命令" }}
        </span>
      </div>
      <input
        v-model="query"
        class="palette-input"
        :placeholder="mode === 'file' ? '输入文件名...' : '输入命令名...'"
        @keydown="onKeydown"
      />
      <div ref="listRef" class="palette-list">
        <div v-if="items.length === 0" class="palette-empty">没有匹配项</div>
        <div
          v-for="(item, i) in items"
          :key="item.id"
          :class="['palette-item', { selected: i === selectedIndex }]"
          @click="selectedIndex = i; selectItem()"
          @mouseenter="selectedIndex = i"
        >
          <span class="pi-icon">{{ item.icon }}</span>
          <div class="pi-content">
            <span class="pi-label">{{ item.label }}</span>
            <span class="pi-detail">{{ item.detail }}</span>
          </div>
        </div>
      </div>
      <div class="palette-footer">
        <span>↑↓ 导航</span>
        <span>Enter 选择</span>
        <span>Esc 关闭</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.palette-overlay {
  position: fixed;
  top: 0; left: 0; right: 0; bottom: 0;
  background: rgba(0, 0, 0, 0.5);
  z-index: 1000;
  display: flex;
  align-items: flex-start;
  justify-content: center;
  padding-top: 80px;
}

.palette-dialog {
  width: 560px;
  max-height: 480px;
  background: var(--bg-secondary);
  border: 1px solid var(--border);
  border-radius: 10px;
  display: flex;
  flex-direction: column;
  box-shadow: 0 8px 32px rgba(0, 0, 0, 0.4);
}

.palette-header {
  padding: 10px 16px 6px;
  font-size: 12px;
  color: var(--text-muted);
}

.palette-title { font-weight: 600; }

.palette-input {
  margin: 0 16px;
  padding: 8px 12px;
  background: var(--bg-primary);
  border: 1px solid var(--border);
  border-radius: 6px;
  color: var(--text-primary);
  font-size: 14px;
  outline: none;
}
.palette-input:focus { border-color: var(--accent); }

.palette-list {
  flex: 1;
  overflow-y: auto;
  padding: 8px 0;
  margin-top: 4px;
}

.palette-empty {
  padding: 20px;
  text-align: center;
  color: var(--text-muted);
  font-size: 13px;
}

.palette-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 16px;
  cursor: pointer;
}

.palette-item.selected {
  background: rgba(233, 69, 96, 0.12);
}

.pi-icon { font-size: 16px; flex-shrink: 0; }

.pi-content {
  display: flex;
  flex-direction: column;
  gap: 1px;
  flex: 1;
  min-width: 0;
}

.pi-label {
  font-size: 13px;
  color: var(--text-primary);
}

.pi-detail {
  font-size: 11px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.palette-footer {
  display: flex;
  gap: 16px;
  padding: 8px 16px;
  border-top: 1px solid var(--border);
  font-size: 11px;
  color: var(--text-muted);
}
</style>
