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

// 右键菜单
const contextMenu = ref<{ visible: boolean; x: number; y: number; node: FileNode | null }>({
  visible: false, x: 0, y: 0, node: null,
});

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
    emit("open-file", node.path, content);
  } catch (e) { console.error("读取失败:", e); }
};

// 右键菜单
const onContextMenu = (e: MouseEvent, node: FileNode) => {
  e.preventDefault();
  contextMenu.value = { visible: true, x: e.clientX, y: e.clientY, node };
};

const closeContextMenu = () => { contextMenu.value.visible = false; };

const ctxNewFile = async () => {
  const node = contextMenu.value.node;
  if (!node) return;
  const name = prompt("新文件名:");
  if (!name) return;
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
  const name = prompt("新目录名:");
  if (!name) return;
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
  if (!confirm(`确定删除 ${node.name}？`)) return;
  try {
    await invoke("delete_file", { path: node.path });
    // 刷新父目录
    for (const root of tree.value) { if (root.children) root.children = await loadDir(root.path); }
  } catch (e) { alert(`删除失败: ${e}`); }
  closeContextMenu();
};

const ctxRename = async () => {
  const node = contextMenu.value.node;
  if (!node) return;
  const newName = prompt("新名称:", node.name);
  if (!newName || newName === node.name) return;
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

// 递归渲染节点
const renderNode = (node: FileNode, depth: number): void => {};

const getFileIcon = (name: string, isDir: boolean): string => {
  if (isDir) return "📁";
  const ext = name.split(".").pop()?.toLowerCase();
  const icons: Record<string, string> = {
    py: "🐍", rs: "🦀", js: "📜", ts: "📜", vue: "💚",
    html: "🌐", css: "🎨", json: "📋", md: "📝", xml: "📄",
    toml: "⚙️", yaml: "⚙️", yml: "⚙️", sh: "💻", go: "🐹",
  };
  return icons[ext || ""] || "📄";
};

onMounted(() => {
  document.addEventListener("click", closeContextMenu);
});
</script>

<template>
  <div class="file-explorer">
    <div class="header">
      <span class="title">资源管理器</span>
      <button class="btn" @click="openProject" title="打开项目">📂</button>
    </div>
    <div class="tree" v-if="tree.length > 0">
      <div class="node-root" v-for="root in tree" :key="root.path">
        <!-- 根节点 -->
        <div class="node" :style="{ paddingLeft: 8 + 'px' }" @click="root.is_dir ? toggleDir(root) : openFile(root)" @contextmenu="onContextMenu($event, root)">
          <span class="icon">{{ getFileIcon(root.name, root.is_dir) }}</span>
          <span class="name">{{ root.name }}</span>
        </div>
        <!-- 递归子节点 -->
        <template v-if="root.is_dir && expanded.has(root.path) && root.children">
          <div v-for="child in root.children" :key="child.path">
            <div class="node" :style="{ paddingLeft: 20 + 'px' }" @click="child.is_dir ? toggleDir(child) : openFile(child)" @contextmenu="onContextMenu($event, child)">
              <span class="icon">{{ getFileIcon(child.name, child.is_dir) }}</span>
              <span class="name">{{ child.name }}</span>
            </div>
            <!-- 二级递归 -->
            <template v-if="child.is_dir && expanded.has(child.path) && child.children">
              <div v-for="gc in child.children" :key="gc.path">
                <div class="node" :style="{ paddingLeft: 32 + 'px' }" @click="gc.is_dir ? toggleDir(gc) : openFile(gc)" @contextmenu="onContextMenu($event, gc)">
                  <span class="icon">{{ getFileIcon(gc.name, gc.is_dir) }}</span>
                  <span class="name">{{ gc.name }}</span>
                </div>
                <!-- 三级递归 -->
                <template v-if="gc.is_dir && expanded.has(gc.path) && gc.children">
                  <div v-for="ggc in gc.children" :key="ggc.path">
                    <div class="node" :style="{ paddingLeft: 44 + 'px' }" @click="ggc.is_dir ? toggleDir(ggc) : openFile(ggc)" @contextmenu="onContextMenu($event, ggc)">
                      <span class="icon">{{ getFileIcon(ggc.name, ggc.is_dir) }}</span>
                      <span class="name">{{ ggc.name }}</span>
                    </div>
                  </div>
                </template>
              </div>
            </template>
          </div>
        </template>
      </div>
    </div>
    <div class="empty" v-else>
      <p>没有打开的项目</p>
      <button class="btn-open" @click="openProject">打开项目</button>
    </div>

    <!-- 右键菜单 -->
    <div v-if="contextMenu.visible" class="context-menu" :style="{ top: contextMenu.y + 'px', left: contextMenu.x + 'px' }" @click.stop>
      <button class="ctx-item" @click="ctxNewFile">📄 新建文件</button>
      <button class="ctx-item" @click="ctxNewDir">📁 新建目录</button>
      <div class="ctx-sep"></div>
      <button class="ctx-item" @click="ctxRename">✏️ 重命名</button>
      <button class="ctx-item" @click="ctxCopyPath">📋 复制路径</button>
      <div class="ctx-sep"></div>
      <button class="ctx-item danger" @click="ctxDelete">🗑️ 删除</button>
    </div>
  </div>
</template>

<style scoped>
.file-explorer { display: flex; flex-direction: column; height: 100%; background: var(--bg-secondary); }
.header { display: flex; align-items: center; justify-content: space-between; padding: 8px 12px; border-bottom: 1px solid var(--border); }
.title { font-size: 11px; font-weight: 600; text-transform: uppercase; color: var(--text-muted); letter-spacing: 0.5px; }
.btn { background: none; border: none; cursor: pointer; font-size: 14px; padding: 2px 6px; border-radius: 4px; }
.btn:hover { background: rgba(255,255,255,0.08); }
.tree { flex: 1; overflow-y: auto; padding: 4px 0; }
.node { display: flex; align-items: center; gap: 6px; padding: 3px 8px; cursor: pointer; font-size: 13px; white-space: nowrap; }
.node:hover { background: rgba(255,255,255,0.05); }
.icon { font-size: 12px; flex-shrink: 0; }
.name { overflow: hidden; text-overflow: ellipsis; }
.empty { display: flex; flex-direction: column; align-items: center; justify-content: center; flex: 1; gap: 12px; color: var(--text-muted); font-size: 13px; }
.btn-open { padding: 6px 16px; background: var(--accent); color: #fff; border: none; border-radius: 6px; cursor: pointer; font-size: 12px; }
.btn-open:hover { background: var(--accent-hover); }

/* 右键菜单 */
.context-menu {
  position: fixed; z-index: 2000; min-width: 160px;
  background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 6px; padding: 4px 0;
  box-shadow: 0 4px 16px rgba(0,0,0,0.4);
}
.ctx-item {
  display: block; width: 100%; padding: 6px 14px;
  background: none; border: none; cursor: pointer;
  font-size: 12px; color: var(--text-primary); text-align: left;
}
.ctx-item:hover { background: rgba(233,69,96,0.1); }
.ctx-item.danger:hover { background: rgba(239,68,68,0.15); color: #ef4444; }
.ctx-sep { height: 1px; background: var(--border); margin: 4px 0; }
</style>
