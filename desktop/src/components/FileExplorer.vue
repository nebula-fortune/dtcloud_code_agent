<script setup lang="ts">
import { ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

interface FileNode {
  name: string;
  path: string;
  is_dir: boolean;
  children?: FileNode[];
}

const emit = defineEmits<{
  "open-file": [path: string, content: string];
}>();

const tree = ref<FileNode[]>([]);
const expanded = ref<Set<string>>(new Set());
const projectPath = ref<string>("");

const loadDir = async (path: string): Promise<FileNode[]> => {
  try {
    const result = await invoke<FileNode[]>("list_directory", { path });
    return result || [];
  } catch {
    return [];
  }
};

const openProject = async () => {
  const selected = await open({ directory: true, multiple: false });
  if (selected && typeof selected === "string") {
    projectPath.value = selected;
    tree.value = await loadDir(selected);
    expanded.value.clear();
    expanded.value.add(selected);
  }
};

const toggleDir = async (node: FileNode) => {
  if (expanded.value.has(node.path)) {
    expanded.value.delete(node.path);
  } else {
    expanded.value.add(node.path);
    if (!node.children) {
      node.children = await loadDir(node.path);
    }
  }
};

const openFile = async (node: FileNode) => {
  try {
    const content = await invoke<string>("read_file", { path: node.path });
    emit("open-file", node.path, content);
  } catch (e) {
    console.error("读取文件失败:", e);
  }
};

const renderTree = (nodes: FileNode[], depth: number = 0): void => {
  // 渲染由模板处理
};

onMounted(() => {
  // 启动时可以自动打开上次的项目
});
</script>

<template>
  <div class="file-explorer">
    <div class="header">
      <span class="title">资源管理器</span>
      <button class="btn" @click="openProject" title="打开项目">📂</button>
    </div>
    <div class="tree" v-if="tree.length > 0">
      <template v-for="node in tree" :key="node.path">
        <div
          class="node"
          :style="{ paddingLeft: 12 + 'px' }"
          @click="node.is_dir ? toggleDir(node) : openFile(node)"
        >
          <span class="icon">{{ node.is_dir ? (expanded.has(node.path) ? '📂' : '📁') : '📄' }}</span>
          <span class="name">{{ node.name }}</span>
        </div>
        <template v-if="node.is_dir && expanded.has(node.path) && node.children">
          <div
            v-for="child in node.children"
            :key="child.path"
            class="node"
            :style="{ paddingLeft: 24 + 'px' }"
            @click="child.is_dir ? toggleDir(child) : openFile(child)"
          >
            <span class="icon">{{ child.is_dir ? (expanded.has(child.path) ? '📂' : '📁') : '📄' }}</span>
            <span class="name">{{ child.name }}</span>
          </div>
        </template>
      </template>
    </div>
    <div class="empty" v-else>
      <p>没有打开的项目</p>
      <button class="btn-open" @click="openProject">打开项目</button>
    </div>
  </div>
</template>

<style scoped>
.file-explorer {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-secondary);
}

.header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
}

.title {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  color: var(--text-muted);
  letter-spacing: 0.5px;
}

.btn {
  background: none;
  border: none;
  cursor: pointer;
  font-size: 14px;
  padding: 2px 6px;
  border-radius: 4px;
}

.btn:hover { background: rgba(255,255,255,0.08); }

.tree {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0;
}

.node {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 3px 8px;
  cursor: pointer;
  font-size: 13px;
  white-space: nowrap;
}

.node:hover { background: rgba(255,255,255,0.05); }

.icon { font-size: 12px; flex-shrink: 0; }
.name { overflow: hidden; text-overflow: ellipsis; }

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  flex: 1;
  gap: 12px;
  color: var(--text-muted);
  font-size: 13px;
}

.btn-open {
  padding: 6px 16px;
  background: var(--accent);
  color: #fff;
  border: none;
  border-radius: 6px;
  cursor: pointer;
  font-size: 12px;
}

.btn-open:hover { background: var(--accent-hover); }
</style>
