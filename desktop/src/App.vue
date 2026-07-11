<script setup lang="ts">
import { ref, defineAsyncComponent, onMounted, onBeforeUnmount, computed } from "vue";
import FileExplorer from "./components/FileExplorer.vue";
import CodeEditor from "./components/CodeEditor.vue";
import TitleBar from "./components/TitleBar.vue";
import StatusBar from "./components/StatusBar.vue";
import CommandPalette from "./components/CommandPalette.vue";
import LoadingSkeleton from "./components/LoadingSkeleton.vue";
import ErrorBoundary from "./components/ErrorBoundary.vue";

// 按需加载组件（减少初始包体）
const ChatPanel = defineAsyncComponent({
  loader: () => import("./components/ChatPanel.vue"),
  loadingComponent: LoadingSkeleton,
});
const TerminalPanel = defineAsyncComponent(() => import("./components/TerminalPanel.vue"));
const DiffPanel = defineAsyncComponent(() => import("./components/DiffPanel.vue"));
const GitPanel = defineAsyncComponent(() => import("./components/GitPanel.vue"));
const BrowserPanel = defineAsyncComponent(() => import("./components/BrowserPanel.vue"));
const SoloPanel = defineAsyncComponent(() => import("./components/SoloPanel.vue"));
const ReviewPanel = defineAsyncComponent(() => import("./components/ReviewPanel.vue"));
const SearchPanel = defineAsyncComponent(() => import("./components/SearchPanel.vue"));
const AgentPanel = defineAsyncComponent(() => import("./components/AgentPanel.vue"));
const SkillsPanel = defineAsyncComponent(() => import("./components/SkillsPanel.vue"));
const RulesPanel = defineAsyncComponent(() => import("./components/RulesPanel.vue"));
const MemoriesPanel = defineAsyncComponent(() => import("./components/MemoriesPanel.vue"));
const McpPanel = defineAsyncComponent(() => import("./components/McpPanel.vue"));
const TasksPanel = defineAsyncComponent(() => import("./components/TasksPanel.vue"));
const FigmaPanel = defineAsyncComponent(() => import("./components/FigmaPanel.vue"));
const ToolsPanel = defineAsyncComponent(() => import("./components/ToolsPanel.vue"));
const SettingsPanel = defineAsyncComponent(() => import("./components/SettingsPanel.vue"));

const currentFile = ref<string>("");
const fileContent = ref<string>("");

// ── 布局状态 ──
// 活动栏：决定侧边栏显示哪个面板
type SidebarView = "explorer" | "search" | "git" | "skills" | "rules" | "memories" | "mcp" | "tools" | "settings";
const activeSidebar = ref<SidebarView | null>("explorer");
const sidebarVisible = ref(true);

// 底部面板：编辑器下方的工具面板
type BottomPanel = "terminal" | "diff" | "review" | "solo" | "tasks" | "figma" | "browser" | "agent" | null;
const bottomPanel = ref<BottomPanel>(null);
const bottomPanelHeight = ref(280);
const resizingBottom = ref(false);

// AI 面板（右侧聊天）
const aiPanelVisible = ref(true);
const aiPanelWidth = ref(400);
const resizingAI = ref(false);

// 模式
type Mode = "build" | "plan";
const mode = ref<Mode>("build");
const toggleMode = () => {
  mode.value = mode.value === "build" ? "plan" : "build";
};

// 命令面板
const paletteVisible = ref(false);
const paletteMode = ref<"file" | "command">("file");

// 状态栏数据
const statusBarData = ref({ model: "glm-5.2", branch: "", tokens: 0, mode: "build", cwd: "" });

const onFileOpen = (path: string, content: string) => {
  currentFile.value = path;
  fileContent.value = content;
};

// ── 活动栏定义 ──
interface ActivityItem {
  id: SidebarView;
  icon: string;
  label: string;
  badge?: string;
}
const activityItems: ActivityItem[] = [
  { id: "explorer", icon: "📁", label: "资源管理器" },
  { id: "search", icon: "🔍", label: "全局搜索" },
  { id: "git", icon: "⎇", label: "源代码管理" },
  { id: "skills", icon: "⚡", label: "技能" },
  { id: "rules", icon: "📜", label: "规则" },
  { id: "memories", icon: "🧠", label: "记忆" },
  { id: "mcp", icon: "🔌", label: "MCP 插件" },
  { id: "tools", icon: "🛠️", label: "高级工具" },
  { id: "settings", icon: "⚙️", label: "设置" },
];

const onActivityClick = (id: SidebarView) => {
  if (activeSidebar.value === id && sidebarVisible.value) {
    // 再次点击同一项 → 折叠侧边栏
    sidebarVisible.value = false;
  } else {
    activeSidebar.value = id;
    sidebarVisible.value = true;
  }
};

// ── 底部面板切换 ──
type BottomPanelId = Exclude<BottomPanel, null>;
const bottomPanelItems: { id: BottomPanelId; icon: string; label: string }[] = [
  { id: "terminal", icon: "💻", label: "终端" },
  { id: "diff", icon: "🔀", label: "变更" },
  { id: "review", icon: "🔍", label: "审查" },
  { id: "solo", icon: "🚀", label: "SOLO" },
  { id: "tasks", icon: "📋", label: "任务" },
  { id: "agent", icon: "🧠", label: "Agent" },
  { id: "browser", icon: "🌐", label: "浏览器" },
  { id: "figma", icon: "🎨", label: "Figma" },
];

const toggleBottomPanel = (id: BottomPanel) => {
  bottomPanel.value = bottomPanel.value === id ? null : id;
};

// ── 拖拽调整面板大小 ──
const startResizeBottom = (e: MouseEvent) => {
  e.preventDefault();
  resizingBottom.value = true;
  const startY = e.clientY;
  const startH = bottomPanelHeight.value;
  const onMove = (ev: MouseEvent) => {
    const delta = startY - ev.clientY;
    bottomPanelHeight.value = Math.max(100, Math.min(600, startH + delta));
  };
  const onUp = () => {
    resizingBottom.value = false;
    document.removeEventListener("mousemove", onMove);
    document.removeEventListener("mouseup", onUp);
  };
  document.addEventListener("mousemove", onMove);
  document.addEventListener("mouseup", onUp);
};

const startResizeAI = (e: MouseEvent) => {
  e.preventDefault();
  resizingAI.value = true;
  const startX = e.clientX;
  const startW = aiPanelWidth.value;
  const onMove = (ev: MouseEvent) => {
    const delta = startX - ev.clientX;
    aiPanelWidth.value = Math.max(280, Math.min(700, startW + delta));
  };
  const onUp = () => {
    resizingAI.value = false;
    document.removeEventListener("mousemove", onMove);
    document.removeEventListener("mouseup", onUp);
  };
  document.addEventListener("mousemove", onMove);
  document.addEventListener("mouseup", onUp);
};

// ── 全局快捷键 ──
const onGlobalKeydown = (e: KeyboardEvent) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "p" && !e.shiftKey) {
    e.preventDefault(); paletteMode.value = "file"; paletteVisible.value = true;
  }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "P" || e.key === "p")) {
    e.preventDefault(); paletteMode.value = "command"; paletteVisible.value = true;
  }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "F" || e.key === "f")) {
    e.preventDefault();
    activeSidebar.value = "search";
    sidebarVisible.value = true;
  }
  if ((e.ctrlKey || e.metaKey) && e.key === "b") {
    e.preventDefault();
    sidebarVisible.value = !sidebarVisible.value;
  }
  if ((e.ctrlKey || e.metaKey) && e.key === "j") {
    e.preventDefault();
    bottomPanel.value = bottomPanel.value ? null : "terminal";
  }
};

const onPaletteOpenFile = (path: string) => { currentFile.value = path; };
const onPaletteCommand = (cmd: string) => {
  if (cmd === "save") return;
  if (cmd === "chat") { aiPanelVisible.value = true; return; }
  // 尝试匹配底部面板
  const bp = bottomPanelItems.find(b => b.id === cmd);
  if (bp) { toggleBottomPanel(bp.id); return; }
  // 尝试匹配侧边栏
  const sb = activityItems.find(a => a.id === cmd);
  if (sb) { onActivityClick(sb.id); return; }
};

// 快捷键帮助面板
const shortcutsVisible = ref(false);
const shortcuts = [
  { keys: "Ctrl+P", desc: "跳转到文件" },
  { keys: "Ctrl+Shift+P", desc: "命令面板" },
  { keys: "Ctrl+Shift+F", desc: "全局搜索" },
  { keys: "Ctrl+B", desc: "切换侧边栏" },
  { keys: "Ctrl+J", desc: "切换底部面板" },
  { keys: "Ctrl+S", desc: "保存当前文件" },
  { keys: "Ctrl+Shift+X", desc: "切换主题" },
  { keys: "Ctrl+Shift+H", desc: "快捷键帮助" },
  { keys: "Tab", desc: "切换模式 (Build/Plan)" },
];

const refreshStatusBar = async () => {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const info = await invoke<{branch:string; commits:any[]}>("git_info").catch(() => ({branch:"",commits:[]}));
    statusBarData.value.branch = info.branch || "";
    const cwd = await invoke<string>("get_project_path").catch(() => "");
    statusBarData.value.cwd = cwd;
    statusBarData.value.mode = mode.value;
  } catch {}
};

// 当前侧边栏组件
const sidebarComponent = computed(() => {
  switch (activeSidebar.value) {
    case "explorer": return FileExplorer;
    case "search": return SearchPanel;
    case "git": return GitPanel;
    case "skills": return SkillsPanel;
    case "rules": return RulesPanel;
    case "memories": return MemoriesPanel;
    case "mcp": return McpPanel;
    case "tools": return ToolsPanel;
    case "settings": return SettingsPanel;
    default: return null;
  }
});

// 底部面板组件
const bottomComponent = computed(() => {
  switch (bottomPanel.value) {
    case "terminal": return TerminalPanel;
    case "diff": return DiffPanel;
    case "review": return ReviewPanel;
    case "solo": return SoloPanel;
    case "tasks": return TasksPanel;
    case "agent": return AgentPanel;
    case "browser": return BrowserPanel;
    case "figma": return FigmaPanel;
    default: return null;
  }
});

// 底部面板当前 label
const bottomLabel = computed(() => {
  const item = bottomPanelItems.find(b => b.id === bottomPanel.value);
  return item?.label || "";
});

onMounted(() => {
  window.addEventListener("keydown", onGlobalKeydown);
  refreshStatusBar();
});
onBeforeUnmount(() => { window.removeEventListener("keydown", onGlobalKeydown); });
</script>

<template>
  <ErrorBoundary>
    <div class="app">
      <TitleBar :mode="mode" @toggle-mode="toggleMode" @toggle-shortcuts="shortcutsVisible = !shortcutsVisible" />

      <div class="main-layout">
        <!-- ── 活动栏 ── -->
        <div class="activity-bar">
          <button
            v-for="item in activityItems"
            :key="item.id"
            :class="['activity-item', { active: activeSidebar === item.id && sidebarVisible }]"
            :title="item.label"
            @click="onActivityClick(item.id)"
          >
            <span class="act-icon">{{ item.icon }}</span>
            <span v-if="item.badge" class="act-badge">{{ item.badge }}</span>
          </button>
          <div class="activity-spacer"></div>
          <button
            class="activity-item"
            :class="{ active: aiPanelVisible }"
            title="AI 助手"
            @click="aiPanelVisible = !aiPanelVisible"
          >
            <span class="act-icon">🤖</span>
          </button>
        </div>

        <!-- ── 侧边栏 ── -->
        <transition name="slide-sidebar">
          <div v-if="sidebarVisible && sidebarComponent" class="sidebar" :style="{ width: 'var(--sidebar-w)' }">
            <component :is="sidebarComponent" @open-file="onFileOpen" />
          </div>
        </transition>

        <!-- ── 中心区：编辑器 + 底部面板 ── -->
        <div class="center">
          <CodeEditor class="editor" :file-path="currentFile" :content="fileContent" />

          <!-- 底部面板 -->
          <div v-if="bottomPanel" class="bottom-panel" :style="{ height: bottomPanelHeight + 'px' }">
            <div class="bottom-panel-header">
              <div class="bp-tabs">
                <button
                  v-for="item in bottomPanelItems"
                  :key="item.id"
                  :class="['bp-tab', { active: bottomPanel === item.id }]"
                  @click="toggleBottomPanel(item.id)"
                >
                  <span>{{ item.icon }}</span>
                  <span class="bp-tab-label">{{ item.label }}</span>
                </button>
              </div>
              <div class="bp-actions">
                <button class="icon-btn" title="关闭" @click="bottomPanel = null">✕</button>
              </div>
            </div>
            <div class="bottom-panel-body">
              <component :is="bottomComponent" :visible="true" @close="bottomPanel = null" v-if="bottomComponent" />
            </div>
            <!-- 拖拽手柄 -->
            <div class="resize-handle resize-horizontal" @mousedown="startResizeBottom"></div>
          </div>
        </div>

        <!-- ── AI 面板（右侧） ── -->
        <div v-if="aiPanelVisible" class="ai-panel" :style="{ width: aiPanelWidth + 'px' }">
          <ChatPanel :mode="mode" />
          <div class="resize-handle resize-vertical" @mousedown="startResizeAI"></div>
        </div>
      </div>

      <!-- ── 状态栏 ── -->
      <StatusBar :data="statusBarData" />

      <!-- 命令面板 -->
      <CommandPalette
        :visible="paletteVisible"
        :mode="paletteMode"
        @close="paletteVisible = false"
        @open-file="onPaletteOpenFile"
        @run-command="onPaletteCommand"
      />

      <!-- 快捷键帮助 -->
      <transition name="fade">
        <div v-if="shortcutsVisible" class="shortcuts-overlay" @click="shortcutsVisible = false">
          <div class="shortcuts-dialog" @click.stop>
            <div class="shortcuts-hdr">
              <span>⌨️ 快捷键</span>
              <button class="icon-btn" @click="shortcutsVisible = false">✕</button>
            </div>
            <div class="shortcuts-body">
              <div v-for="s in shortcuts" :key="s.keys" class="shortcut-row">
                <kbd>{{ s.keys }}</kbd>
                <span>{{ s.desc }}</span>
              </div>
            </div>
          </div>
        </div>
      </transition>
    </div>
  </ErrorBoundary>
</template>

<style scoped>
.app {
  display: flex;
  flex-direction: column;
  height: 100vh;
}

.main-layout {
  display: flex;
  flex: 1;
  overflow: hidden;
}

/* ── 活动栏 ── */
.activity-bar {
  display: flex;
  flex-direction: column;
  width: var(--activitybar-w);
  flex-shrink: 0;
  background: var(--bg-elevated);
  border-right: 1px solid var(--border);
  padding: var(--space-1) 0;
  gap: 2px;
}

.activity-item {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 42px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  transition: all var(--transition-fast);
}

.activity-item:hover {
  color: var(--text-primary);
}

.activity-item.active {
  color: var(--text-primary);
}

.activity-item.active::before {
  content: '';
  position: absolute;
  left: 0;
  top: 6px;
  bottom: 6px;
  width: 2px;
  background: var(--accent);
  border-radius: 0 2px 2px 0;
}

.act-icon {
  font-size: 18px;
}

.act-badge {
  position: absolute;
  top: 4px;
  right: 4px;
  min-width: 14px;
  height: 14px;
  padding: 0 4px;
  background: var(--accent);
  color: #fff;
  font-size: 9px;
  font-weight: 700;
  border-radius: var(--radius-full);
  display: flex;
  align-items: center;
  justify-content: center;
}

.activity-spacer {
  flex: 1;
}

/* ── 侧边栏 ── */
.sidebar {
  flex-shrink: 0;
  border-right: 1px solid var(--border);
  background: var(--bg-surface);
  overflow: hidden;
}

.slide-sidebar-enter-active,
.slide-sidebar-leave-active {
  transition: width var(--transition), opacity var(--transition);
}
.slide-sidebar-enter-from,
.slide-sidebar-leave-to {
  width: 0 !important;
  opacity: 0;
}

/* ── 中心区 ── */
.center {
  display: flex;
  flex-direction: column;
  flex: 1;
  overflow: hidden;
  min-width: 0;
}

.editor {
  flex: 1;
  overflow: hidden;
}

/* ── 底部面板 ── */
.bottom-panel {
  position: relative;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  border-top: 1px solid var(--border);
  background: var(--bg-surface);
}

.bottom-panel-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: 34px;
  padding: 0 var(--space-1) 0 0;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-overlay);
}

.bp-tabs {
  display: flex;
  height: 100%;
}

.bp-tab {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  padding: 0 var(--space-3);
  border: none;
  border-right: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 12px;
  transition: all var(--transition-fast);
}

.bp-tab:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.bp-tab.active {
  background: var(--bg-surface);
  color: var(--text-primary);
  border-top: 2px solid var(--accent);
  margin-top: -1px;
}

.bp-tab-label {
  font-weight: 500;
}

.bp-actions {
  display: flex;
  gap: 2px;
}

.bottom-panel-body {
  flex: 1;
  overflow: hidden;
}

/* ── AI 面板 ── */
.ai-panel {
  position: relative;
  flex-shrink: 0;
  border-left: 1px solid var(--border);
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

/* ── 拖拽手柄 ── */
.resize-handle {
  position: absolute;
  background: transparent;
  z-index: 10;
}

.resize-horizontal {
  top: -2px;
  left: 0;
  right: 0;
  height: 4px;
  cursor: ns-resize;
}

.resize-vertical {
  top: 0;
  bottom: 0;
  left: -2px;
  width: 4px;
  cursor: ew-resize;
}

.resize-handle:hover {
  background: var(--accent);
  opacity: 0.3;
}

/* ── 快捷键帮助 ── */
.shortcuts-overlay {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.5);
  z-index: 1000;
  display: flex;
  align-items: center;
  justify-content: center;
}

.shortcuts-dialog {
  background: var(--bg-surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  padding: var(--space-5);
  min-width: 420px;
  max-width: 520px;
}

.shortcuts-hdr {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 15px;
  font-weight: 700;
  color: var(--text-primary);
  margin-bottom: var(--space-4);
}

.shortcuts-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.shortcut-row {
  display: flex;
  align-items: center;
  gap: var(--space-4);
  font-size: 13px;
  padding: var(--space-1) 0;
}

.shortcut-row kbd {
  background: var(--bg-elevated);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  padding: 3px 10px;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--accent-text);
  min-width: 140px;
  text-align: center;
}

.shortcut-row span {
  color: var(--text-secondary);
}

/* ── 过渡动画 ── */
.fade-enter-active,
.fade-leave-active {
  transition: opacity var(--transition);
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}
</style>
