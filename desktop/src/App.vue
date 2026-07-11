<script setup lang="ts">
import { ref, defineAsyncComponent, onMounted, onBeforeUnmount } from "vue";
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

// 面板切换
type Panel = "chat" | "terminal" | "diff" | "git" | "browser" | "solo" | "review" | "search" | "agent" | "skills" | "rules" | "memories" | "mcp" | "tasks" | "figma" | "tools" | "settings";
const activePanel = ref<Panel>("chat");
const bottomPanelVisible = ref<Panel | null>(null);

// 命令面板
const paletteVisible = ref(false);
const paletteMode = ref<"file" | "command">("file");

// 状态栏数据
const statusBarData = ref({ model: "", branch: "", tokens: 0, mode: "build", cwd: "" });

const onFileOpen = (path: string, content: string) => {
  currentFile.value = path;
  fileContent.value = content;
};

const toggleBottomPanel = (panel: Panel) => {
  if (bottomPanelVisible.value === panel) {
    bottomPanelVisible.value = null;
  } else {
    bottomPanelVisible.value = panel;
  }
};

// 标签栏分组定义
const tabGroups = [
  {
    name: "AI",
    items: [
      { id: "chat" as Panel, icon: "🤖", label: "AI 聊天" },
      { id: "solo" as Panel, icon: "🚀", label: "SOLO 模式" },
      { id: "review" as Panel, icon: "🔍", label: "代码审查" },
      { id: "tasks" as Panel, icon: "📋", label: "多任务并行" },
      { id: "agent" as Panel, icon: "🧠", label: "Agent 管理" },
    ],
  },
  {
    name: "开发",
    items: [
      { id: "terminal" as Panel, icon: "💻", label: "终端" },
      { id: "diff" as Panel, icon: "🔀", label: "代码变更" },
      { id: "git" as Panel, icon: "📦", label: "Git" },
      { id: "search" as Panel, icon: "🔎", label: "全局搜索" },
      { id: "figma" as Panel, icon: "🎨", label: "Figma 还原" },
    ],
  },
  {
    name: "工具",
    items: [
      { id: "browser" as Panel, icon: "🌐", label: "浏览器" },
      { id: "skills" as Panel, icon: "⚡", label: "技能" },
      { id: "rules" as Panel, icon: "📜", label: "规则" },
      { id: "memories" as Panel, icon: "💾", label: "记忆" },
      { id: "mcp" as Panel, icon: "🔌", label: "MCP 插件" },
      { id: "tools" as Panel, icon: "🛠️", label: "高级工具" },
      { id: "settings" as Panel, icon: "⚙️", label: "设置" },
    ],
  },
];

const onGlobalKeydown = (e: KeyboardEvent) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "p" && !e.shiftKey) {
    e.preventDefault(); paletteMode.value = "file"; paletteVisible.value = true;
  }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "P" || e.key === "p")) {
    e.preventDefault(); paletteMode.value = "command"; paletteVisible.value = true;
  }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "F" || e.key === "f")) {
    e.preventDefault(); toggleBottomPanel("search");
  }
};

const onPaletteOpenFile = (path: string) => { currentFile.value = path; };
const onPaletteCommand = (cmd: string) => {
  if (cmd === "save") return;
  if (cmd === "chat") { activePanel.value = "chat"; bottomPanelVisible.value = null; return; }
  toggleBottomPanel(cmd as Panel);
};

// 快捷键帮助面板
const shortcutsVisible = ref(false);

const shortcuts = [
  { keys: "Ctrl+P", desc: "跳转到文件" },
  { keys: "Ctrl+Shift+P", desc: "命令面板" },
  { keys: "Ctrl+Shift+F", desc: "全局搜索" },
  { keys: "Ctrl+S", desc: "保存当前文件" },
  { keys: "Ctrl+Shift+X", desc: "切换主题" },
];

const refreshStatusBar = async () => {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const info = await invoke<{branch:string; commits:any[]}>("git_info").catch(() => ({branch:"",commits:[]}));
    statusBarData.value.branch = info.branch || "";
    const cwd = await invoke<string>("get_project_path").catch(() => "");
    statusBarData.value.cwd = cwd;
  } catch {}
};

onMounted(() => {
  window.addEventListener("keydown", onGlobalKeydown);
  refreshStatusBar();
});
onBeforeUnmount(() => { window.removeEventListener("keydown", onGlobalKeydown); });
</script>

<template>
  <ErrorBoundary>
    <div class="app">
    <TitleBar />
    <div class="main-layout">
      <FileExplorer class="sidebar" @open-file="onFileOpen" />

      <div class="center">
        <CodeEditor class="editor" :file-path="currentFile" :content="fileContent" />
        <!-- 底部面板 -->
        <div class="bottom-panels" v-if="bottomPanelVisible">
          <TerminalPanel v-if="bottomPanelVisible === 'terminal'" :visible="true" @close="bottomPanelVisible = null" />
          <DiffPanel v-if="bottomPanelVisible === 'diff'" :visible="true" @close="bottomPanelVisible = null" />
          <GitPanel v-if="bottomPanelVisible === 'git'" :visible="true" @close="bottomPanelVisible = null" />
          <BrowserPanel v-if="bottomPanelVisible === 'browser'" :visible="true" @close="bottomPanelVisible = null" />
          <SoloPanel v-if="bottomPanelVisible === 'solo'" :visible="true" @close="bottomPanelVisible = null" />
          <ReviewPanel v-if="bottomPanelVisible === 'review'" :visible="true" @close="bottomPanelVisible = null" />
          <SearchPanel v-if="bottomPanelVisible === 'search'" :visible="true" @close="bottomPanelVisible = null" />
          <AgentPanel v-if="bottomPanelVisible === 'agent'" :visible="true" @close="bottomPanelVisible = null" />
          <SkillsPanel v-if="bottomPanelVisible === 'skills'" :visible="true" @close="bottomPanelVisible = null" />
          <RulesPanel v-if="bottomPanelVisible === 'rules'" :visible="true" @close="bottomPanelVisible = null" />
          <MemoriesPanel v-if="bottomPanelVisible === 'memories'" :visible="true" @close="bottomPanelVisible = null" />
          <McpPanel v-if="bottomPanelVisible === 'mcp'" :visible="true" @close="bottomPanelVisible = null" />
          <TasksPanel v-if="bottomPanelVisible === 'tasks'" :visible="true" @close="bottomPanelVisible = null" />
          <FigmaPanel v-if="bottomPanelVisible === 'figma'" :visible="true" @close="bottomPanelVisible = null" />
          <ToolsPanel v-if="bottomPanelVisible === 'tools'" :visible="true" @close="bottomPanelVisible = null" />
          <SettingsPanel v-if="bottomPanelVisible === 'settings'" :visible="true" @close="bottomPanelVisible = null" />
        </div>
      </div>

      <!-- 右侧：标签栏 + 聊天 -->
      <div class="right-panel">
        <div class="panel-tabs">
          <template v-for="group in tabGroups" :key="group.name">
            <div class="tab-group" v-if="group.items.length > 0">
              <div class="tab-group-label">{{ group.name }}</div>
              <button
                v-for="item in group.items"
                :key="item.id"
                :class="{ active: bottomPanelVisible === item.id || (item.id === 'chat' && activePanel === 'chat' && !bottomPanelVisible) }"
                @click="item.id === 'chat' ? (activePanel = 'chat', bottomPanelVisible = null) : toggleBottomPanel(item.id)"
                :title="item.label"
              >{{ item.icon }}</button>
            </div>
          </template>
        </div>
        <ChatPanel v-show="activePanel === 'chat' && !bottomPanelVisible" class="chat" />
      </div>
    </div>
    <!-- 底部状态栏 -->
    <StatusBar :data="statusBarData" />
    <!-- 命令面板 -->
    <CommandPalette :visible="paletteVisible" :mode="paletteMode" @close="paletteVisible = false" @open-file="onPaletteOpenFile" @run-command="onPaletteCommand" />
    <!-- 快捷键帮助 -->
    <div v-if="shortcutsVisible" class="shortcuts-overlay" @click="shortcutsVisible = false">
      <div class="shortcuts-dialog" @click.stop>
        <div class="shortcuts-hdr">⌨️ 快捷键</div>
        <div class="shortcuts-body">
          <div v-for="s in shortcuts" :key="s.keys" class="shortcut-row">
            <kbd>{{ s.keys }}</kbd>
            <span>{{ s.desc }}</span>
          </div>
        </div>
        <button class="shortcuts-ok" @click="shortcutsVisible = false">知道了</button>
      </div>
    </div>
  </div>
  </ErrorBoundary>
</template>

<style scoped>
.app { display: flex; flex-direction: column; height: 100vh; }
.main-layout { display: flex; flex: 1; overflow: hidden; }
.sidebar { width: 240px; flex-shrink: 0; border-right: 1px solid var(--border); }
.center { display: flex; flex-direction: column; flex: 1; overflow: hidden; }
.editor { flex: 1; overflow: hidden; }
.bottom-panels { height: 280px; flex-shrink: 0; border-top: 1px solid var(--border); background: var(--bg-primary); }
.right-panel { display: flex; width: 420px; flex-shrink: 0; border-left: 1px solid var(--border); }
.panel-tabs { display: flex; flex-direction: column; width: 44px; background: var(--bg-tertiary); border-right: 1px solid var(--border); padding: 4px 0; gap: 2px; overflow-y: auto; }
.tab-group { display: flex; flex-direction: column; gap: 1px; padding: 4px 0; border-bottom: 1px solid rgba(42,42,90,0.3); }
.tab-group-label { font-size: 7px; color: #444; text-align: center; margin-bottom: 2px; text-transform: uppercase; letter-spacing: 0.5px; }
.panel-tabs button { width: 44px; height: 36px; border: none; background: transparent; color: var(--text-muted); cursor: pointer; font-size: 15px; transition: all 0.15s; }
.panel-tabs button:hover { background: rgba(255,255,255,0.06); color: var(--text-primary); }
.panel-tabs button.active { background: rgba(233,69,96,0.15); color: var(--accent); border-left: 3px solid var(--accent); }
.chat { flex: 1; }

/* 快捷键帮助 */
.shortcuts-overlay { position: fixed; inset: 0; background: rgba(0,0,0,0.5); z-index: 1000; display: flex; align-items: center; justify-content: center; }
.shortcuts-dialog { background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 10px; padding: 20px; min-width: 400px; }
.shortcuts-hdr { font-size: 16px; font-weight: 700; color: var(--text-primary); margin-bottom: 16px; }
.shortcuts-body { display: flex; flex-direction: column; gap: 8px; margin-bottom: 16px; }
.shortcut-row { display: flex; align-items: center; gap: 16px; font-size: 13px; }
.shortcut-row kbd { background: var(--bg-tertiary); border: 1px solid var(--border); border-radius: 4px; padding: 3px 8px; font-family: var(--font-mono); font-size: 12px; color: var(--accent); min-width: 120px; }
.shortcut-row span { color: var(--text-primary); }
.shortcuts-ok { width: 100%; padding: 8px; background: var(--accent); color: #fff; border: none; border-radius: 6px; cursor: pointer; font-size: 13px; font-weight: 600; }
</style>
