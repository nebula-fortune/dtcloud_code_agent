<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

const emit = defineEmits<{
  "open-file": [path: string, content: string];
}>();

const tree = ref<FileNode[]>([]);
const expanded = ref<Set<string>>(new Set());
const projectPath = ref<string>("");
const selectedPath = ref<string>("");

// ── 内联输入弹窗（替代原生 prompt/confirm） ──
const inlineInput = ref<{ visible: boolean; title: string; defaultValue: string; confirmText: string; resolve: ((v: string | null) => void) | null }>({
  visible: false, title: "", defaultValue: "", confirmText: "确定", resolve: null,
});
const inlineInputValue = ref("");

const showInlineInput = (title: string, defaultVal: string = "", confirmText = "确定"): Promise<string | null> => {
  return new Promise((resolve) => {
    inlineInput.value = { visible: true, title, defaultValue: defaultVal, confirmText, resolve };
    inlineInputValue.value = defaultVal;
    nextTickFocus();
  });
};

const confirmInlineInput = () => {
  const val = inlineInputValue.value.trim();
  inlineInput.value.visible = false;
  inlineInput.value.resolve?.(val || null);
  inlineInput.value.resolve = null;
};

const cancelInlineInput = () => {
  inlineInput.value.visible = false;
  inlineInput.value.resolve?.(null);
  inlineInput.value.resolve = null;
};

const inlineInputRef = ref<HTMLInputElement | null>(null);
const nextTickFocus = () => {
  setTimeout(() => inlineInputRef.value?.focus(), 50);
};

// ── 内联确认弹窗 ──
const inlineConfirm = ref<{ visible: boolean; message: string; resolve: ((v: boolean) => void) | null }>({
  visible: false, message: "", resolve: null,
});

const showInlineConfirm = (message: string): Promise<boolean> => {
  return new Promise((resolve) => {
    inlineConfirm.value = { visible: true, message, resolve };
  });
};

const confirmInlineConfirm = () => {
  inlineConfirm.value.visible = false;
  inlineConfirm.value.resolve?.(true);
  inlineConfirm.value.resolve = null;
};

const cancelInlineConfirm = () => {
  inlineConfirm.value.visible = false;
  inlineConfirm.value.resolve?.(false);
  inlineConfirm.value.resolve = null;
};

// ── 文件操作 ──
const loadDir = async (path: string): Promise<FileNode[]> => {
  try {
    return await invoke<FileNode[]>("list_directory", { path }) || [];
  } catch { return []; }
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
    selectedPath.value = node.path;
    emit("open-file", node.path, content);
  } catch (e) { console.error("读取失败:", e); }
};

// ── 右键菜单 ──
const contextMenu = ref<{ visible: boolean; x: number; y: number; node: FileNode | null }>({
  visible: false, x: 0, y: 0, node: null,
});

const onContextMenu = (e: MouseEvent, node: FileNode) => {
  e.preventDefault();
  e.stopPropagation();
  contextMenu.value = { visible: true, x: e.clientX, y: e.clientY, node };
};

const closeContextMenu = () => { contextMenu.value.visible = false; };

const ctxNewFile = async () => {
  const node = contextMenu.value.node;
  if (!node) return;
  const name = await showInlineInput("新文件名", "", "创建");
  if (!name) { closeContextMenu(); return; }
  const path = node.is_dir ? `${node.path}/${name}` : `${node.path}/../${name}`;
  try {
    await invoke("write_file", { path, content: "" });
    if (node.is_dir && expanded.value.has(node.path)) {
      node.children = await loadDir(node.path);
    }
  } catch (e) { alert(`创建失败: ${e}`); }
  closeContextMenu();
};

const ctxNewDir = async () => {
  const node = contextMenu.value.node;
  if (!node) return;
  const name = await showInlineInput("新目录名", "", "创建");
  if (!name) { closeContextMenu(); return; }
  const path = node.is_dir ? `${node.path}/${name}` : `${node.path}/../${name}`;
  try {
    await invoke("write_file", { path: `${path}/.gitkeep`, content: "" });
    if (node.is_dir && expanded.value.has(node.path)) {
      node.children = await loadDir(node.path);
    }
  } catch (e) { alert(`创建失败: ${e}`); }
  closeContextMenu();
};

const ctxDelete = async () => {
  const node = contextMenu.value.node;
  if (!node) return;
  const ok = await showInlineConfirm(`确定删除 ${node.name}？`);
  if (!ok) { closeContextMenu(); return; }
  try {
    await invoke("delete_file", { path: node.path });
    for (const root of tree.value) { if (root.children) root.children = await loadDir(root.path); }
  } catch (e) { alert(`删除失败: ${e}`); }
  closeContextMenu();
};

const ctxRename = async () => {
  const node = contextMenu.value.node;
  if (!node) return;
  const newName = await showInlineInput("新名称", node.name, "重命名");
  if (!newName || newName === node.name) { closeContextMenu(); return; }
  const newPath = node.path.replace(/[^/]+$/, newName);
  try {
    await invoke("rename_file", { oldPath: node.path, newPath });
    for (const root of tree.value) { if (root.children) root.children = await loadDir(root.path); }
  } catch (e) { alert(`重命名失败: ${e}`); }
  closeContextMenu();
};

const ctxCopyPath = () => {
  const node = contextMenu.value.node;
  if (!node) return;
  navigator.clipboard.writeText(node.path);
  closeContextMenu();
};

onMounted(() => {
  document.addEventListener("click", closeContextMenu);
});
onBeforeUnmount(() => {
  document.removeEventListener("click", closeContextMenu);
});
</script>

<template>
  <div class="file-explorer" @click.stop>
    <div class="fe-header">
      <span class="fe-title">资源管理器</span>
      <div class="fe-actions">
        <button class="icon-btn" title="新建文件" @click="ctxNewFile">📄</button>
        <button class="icon-btn" title="新建目录" @click="ctxNewDir">📁</button>
        <button class="icon-btn" title="打开项目" @click="openProject">📂</button>
      </div>
    </div>

    <div class="tree" v-if="tree.length > 0">
      <FileTreeNode
        v-for="root in tree"
        :key="root.path"
        :node="root"
        :depth="0"
        :expanded="expanded"
        :selected="selectedPath"
        @toggle-dir="toggleDir"
        @open-file="openFile"
        @contextmenu="onContextMenu"
      />
    </div>

    <div class="empty" v-else>
      <div class="empty-icon">📂</div>
      <p>没有打开的项目</p>
      <button class="btn btn-primary" @click="openProject">打开项目</button>
    </div>

    <!-- 右键菜单 -->
    <div
      v-if="contextMenu.visible"
      class="context-menu"
      :style="{ top: contextMenu.y + 'px', left: contextMenu.x + 'px' }"
      @click.stop
    >
      <button class="ctx-item" @click="ctxNewFile">
        <span class="ctx-icon">📄</span> 新建文件
      </button>
      <button class="ctx-item" @click="ctxNewDir">
        <span class="ctx-icon">📁</span> 新建目录
      </button>
      <div class="ctx-sep"></div>
      <button class="ctx-item" @click="ctxRename">
        <span class="ctx-icon">✏️</span> 重命名
      </button>
      <button class="ctx-item" @click="ctxCopyPath">
        <span class="ctx-icon">📋</span> 复制路径
      </button>
      <div class="ctx-sep"></div>
      <button class="ctx-item danger" @click="ctxDelete">
        <span class="ctx-icon">🗑️</span> 删除
      </button>
    </div>

    <!-- 内联输入弹窗 -->
    <div v-if="inlineInput.visible" class="inline-overlay" @click="cancelInlineInput">
      <div class="inline-dialog" @click.stop>
        <div class="inline-title">{{ inlineInput.title }}</div>
        <input
          ref="inlineInputRef"
          v-model="inlineInputValue"
          class="inline-input"
          @keydown.enter="confirmInlineInput"
          @keydown.escape="cancelInlineInput"
        />
        <div class="inline-actions">
          <button class="btn" @click="cancelInlineInput">取消</button>
          <button class="btn btn-primary" @click="confirmInlineInput">{{ inlineInput.confirmText }}</button>
        </div>
      </div>
    </div>

    <!-- 内联确认弹窗 -->
    <div v-if="inlineConfirm.visible" class="inline-overlay" @click="cancelInlineConfirm">
      <div class="inline-dialog" @click.stop>
        <div class="inline-title">确认</div>
        <p class="inline-message">{{ inlineConfirm.message }}</p>
        <div class="inline-actions">
          <button class="btn" @click="cancelInlineConfirm">取消</button>
          <button class="btn btn-danger" @click="confirmInlineConfirm">确定</button>
        </div>
      </div>
    </div>
  </div>
</template>

<script lang="ts">
import { defineComponent, h, resolveComponent } from "vue";

export interface FileNode {
  name: string;
  path: string;
  is_dir: boolean;
  children?: FileNode[];
}

// 递归树节点组件：支持无限层级渲染
export const FileTreeNode = defineComponent({
  name: "FileTreeNode",
  props: {
    node: { type: Object as () => FileNode, required: true },
    depth: { type: Number, required: true },
    expanded: { type: Object as () => Set<string>, required: true },
    selected: { type: String, default: "" },
  },
  emits: ["toggle-dir", "open-file", "contextmenu"],
  setup(props, { emit }) {
    const getFileIcon = (name: string, isDir: boolean): string => {
      if (isDir) return "📁";
      const ext = name.split(".").pop()?.toLowerCase();
      const icons: Record<string, string> = {
        py: "🐍", rs: "🦀", js: "📜", ts: "📜", vue: "💚",
        html: "🌐", css: "🎨", json: "📋", md: "📝", xml: "📄",
        toml: "⚙️", yaml: "⚙️", yml: "⚙️", sh: "💻",
      };
      return icons[ext || ""] || "📄";
    };

    return () => {
      const node = props.node;
      const isOpen = props.expanded.has(node.path);
      const isSelected = props.selected === node.path;
      const indent = 8 + props.depth * 14;

      const childNodes: any[] = [];
      if (node.is_dir && isOpen && node.children) {
        for (const child of node.children) {
          childNodes.push(
            h(resolveComponent("FileTreeNode") as any, {
              key: child.path,
              node: child,
              depth: props.depth + 1,
              expanded: props.expanded,
              selected: props.selected,
              onToggleDir: (n: FileNode) => emit("toggle-dir", n),
              onOpenFile: (n: FileNode) => emit("open-file", n),
              onContextmenu: (e: MouseEvent, n: FileNode) => emit("contextmenu", e, n),
            })
          );
        }
      }

      return h("div", { class: "tree-node-wrap" }, [
        h(
          "div",
          {
            class: ["tree-node", { selected: isSelected, dir: node.is_dir }],
            style: { paddingLeft: indent + "px" },
            onClick: () => node.is_dir ? emit("toggle-dir", node) : emit("open-file", node),
            onContextmenu: (e: MouseEvent) => emit("contextmenu", e, node),
          },
          [
            h("span", { class: ["toggle-arrow", { expanded: isOpen }] },
              node.is_dir ? (isOpen ? "▾" : "▸") : " "
            ),
            h("span", { class: "node-icon" }, getFileIcon(node.name, node.is_dir)),
            h("span", { class: "node-name" }, node.name),
          ]
        ),
        h("div", { class: "tree-children" }, childNodes),
      ]);
    };
  },
});

export default {
  components: { FileTreeNode },
};
</script>

<style scoped>
.file-explorer {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-surface);
  overflow: hidden;
}

.fe-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: 36px;
  padding: 0 var(--space-2) 0 var(--space-3);
  border-bottom: 1px solid var(--border);
  flex-shrink: 0;
}

.fe-title {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.5px;
  color: var(--text-secondary);
}

.fe-actions {
  display: flex;
  gap: 2px;
}

.fe-actions .icon-btn {
  width: 24px;
  height: 24px;
  font-size: 13px;
}

.tree {
  flex: 1;
  overflow-y: auto;
  padding: var(--space-1) 0;
}

:deep(.tree-node) {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 2px var(--space-2);
  cursor: pointer;
  font-size: 13px;
  white-space: nowrap;
  color: var(--text-primary);
  transition: background var(--transition-fast);
}

:deep(.tree-node:hover) {
  background: var(--bg-hover);
}

:deep(.tree-node.selected) {
  background: var(--bg-selected);
}

:deep(.toggle-arrow) {
  width: 12px;
  font-size: 10px;
  color: var(--text-muted);
  text-align: center;
  flex-shrink: 0;
  transition: transform var(--transition-fast);
}

:deep(.node-icon) {
  font-size: 12px;
  flex-shrink: 0;
}

:deep(.node-name) {
  overflow: hidden;
  text-overflow: ellipsis;
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  flex: 1;
  gap: var(--space-3);
  color: var(--text-muted);
  font-size: 13px;
}

.empty-icon { font-size: 36px; opacity: 0.4; }

/* ── 右键菜单 ── */
.context-menu {
  position: fixed;
  z-index: 2000;
  min-width: 180px;
  background: var(--bg-surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  padding: var(--space-1) 0;
  box-shadow: var(--shadow-md);
}

.ctx-item {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  width: 100%;
  padding: 6px var(--space-3);
  background: none;
  border: none;
  cursor: pointer;
  font-size: 12px;
  color: var(--text-primary);
  text-align: left;
  transition: background var(--transition-fast);
}

.ctx-item:hover { background: var(--bg-hover); }
.ctx-item.danger:hover { background: var(--error-bg); color: var(--error); }

.ctx-icon { font-size: 12px; width: 16px; text-align: center; }
.ctx-sep { height: 1px; background: var(--border); margin: var(--space-1) 0; }

/* ── 内联弹窗 ── */
.inline-overlay {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.4);
  z-index: 3000;
  display: flex;
  align-items: center;
  justify-content: center;
}

.inline-dialog {
  background: var(--bg-surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  padding: var(--space-4);
  min-width: 360px;
}

.inline-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
  margin-bottom: var(--space-3);
}

.inline-message {
  font-size: 13px;
  color: var(--text-secondary);
  margin-bottom: var(--space-4);
  line-height: 1.5;
}

.inline-input {
  width: 100%;
  padding: var(--space-2) var(--space-3);
  background: var(--bg-base);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  color: var(--text-primary);
  font-size: 13px;
  outline: none;
  margin-bottom: var(--space-3);
}

.inline-input:focus { border-color: var(--border-focus); }

.inline-actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
