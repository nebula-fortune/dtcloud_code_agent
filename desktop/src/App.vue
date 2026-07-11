<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from "vue";
import FileExplorer from "./components/FileExplorer.vue";
import CodeEditor from "./components/CodeEditor.vue";
import ChatPanel from "./components/ChatPanel.vue";
import TitleBar from "./components/TitleBar.vue";
import TerminalPanel from "./components/TerminalPanel.vue";
import DiffPanel from "./components/DiffPanel.vue";
import GitPanel from "./components/GitPanel.vue";
import BrowserPanel from "./components/BrowserPanel.vue";
import SoloPanel from "./components/SoloPanel.vue";
import ReviewPanel from "./components/ReviewPanel.vue";
import SearchPanel from "./components/SearchPanel.vue";
import CommandPalette from "./components/CommandPalette.vue";
import AgentPanel from "./components/AgentPanel.vue";
import SkillsPanel from "./components/SkillsPanel.vue";
import RulesPanel from "./components/RulesPanel.vue";
import MemoriesPanel from "./components/MemoriesPanel.vue";
import McpPanel from "./components/McpPanel.vue";
import TasksPanel from "./components/TasksPanel.vue";
import FigmaPanel from "./components/FigmaPanel.vue";
import ToolsPanel from "./components/ToolsPanel.vue";

const currentFile = ref<string>("");
const fileContent = ref<string>("");

// 面板切换
type Panel = "chat" | "terminal" | "diff" | "git" | "browser" | "solo" | "review" | "search" | "agent" | "skills" | "rules" | "memories" | "mcp" | "tasks" | "figma" | "tools";
const activePanel = ref<Panel>("chat");
const bottomPanelVisible = ref<Panel | null>(null);

// 命令面板
const paletteVisible = ref(false);
const paletteMode = ref<"file" | "command">("file");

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

// 全局快捷键
const onGlobalKeydown = (e: KeyboardEvent) => {
  // Ctrl+P: 跳转文件
  if ((e.ctrlKey || e.metaKey) && e.key === "p" && !e.shiftKey) {
    e.preventDefault();
    paletteMode.value = "file";
    paletteVisible.value = true;
  }
  // Ctrl+Shift+P: 命令面板
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "P" || e.key === "p")) {
    e.preventDefault();
    paletteMode.value = "command";
    paletteVisible.value = true;
  }
  // Ctrl+Shift+F: 搜索
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "F" || e.key === "f")) {
    e.preventDefault();
    toggleBottomPanel("search");
  }
};

const onPaletteOpenFile = (path: string) => {
  // 触发文件树打开
  currentFile.value = path;
};

const onPaletteCommand = (cmd: string) => {
  if (cmd === "save") return;
  if (cmd === "chat") {
    activePanel.value = "chat";
    bottomPanelVisible.value = null;
    return;
  }
  toggleBottomPanel(cmd as Panel);
};

onMounted(() => {
  window.addEventListener("keydown", onGlobalKeydown);
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onGlobalKeydown);
});
</script>

<template>
  <div class="app">
    <TitleBar />
    <div class="main-layout">
      <FileExplorer class="sidebar" @open-file="onFileOpen" />

      <div class="center">
        <CodeEditor
          class="editor"
          :file-path="currentFile"
          :content="fileContent"
        />
        <!-- 底部面板 -->
        <div class="bottom-panels" v-if="bottomPanelVisible">
          <TerminalPanel
            v-if="bottomPanelVisible === 'terminal'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <DiffPanel
            v-if="bottomPanelVisible === 'diff'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <GitPanel
            v-if="bottomPanelVisible === 'git'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <BrowserPanel
            v-if="bottomPanelVisible === 'browser'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <SoloPanel
            v-if="bottomPanelVisible === 'solo'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <ReviewPanel
            v-if="bottomPanelVisible === 'review'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <SearchPanel
            v-if="bottomPanelVisible === 'search'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <AgentPanel
            v-if="bottomPanelVisible === 'agent'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <SkillsPanel
            v-if="bottomPanelVisible === 'skills'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <RulesPanel
            v-if="bottomPanelVisible === 'rules'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <MemoriesPanel
            v-if="bottomPanelVisible === 'memories'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <McpPanel
            v-if="bottomPanelVisible === 'mcp'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <TasksPanel
            v-if="bottomPanelVisible === 'tasks'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <FigmaPanel
            v-if="bottomPanelVisible === 'figma'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
          <ToolsPanel
            v-if="bottomPanelVisible === 'tools'"
            :visible="true"
            @close="bottomPanelVisible = null"
          />
        </div>
      </div>

      <!-- 右侧面板 -->
      <div class="right-panel">
        <div class="panel-tabs">
          <button
            :class="{ active: activePanel === 'chat' }"
            @click="activePanel = 'chat'"
            title="AI 聊天"
          >🤖</button>
          <button
            :class="{ active: bottomPanelVisible === 'terminal' }"
            @click="toggleBottomPanel('terminal')"
            title="终端"
          >💻</button>
          <button
            :class="{ active: bottomPanelVisible === 'diff' }"
            @click="toggleBottomPanel('diff')"
            title="代码变更"
          >🔀</button>
          <button
            :class="{ active: bottomPanelVisible === 'git' }"
            @click="toggleBottomPanel('git')"
            title="Git"
          >📦</button>
          <button
            :class="{ active: bottomPanelVisible === 'browser' }"
            @click="toggleBottomPanel('browser')"
            title="浏览器"
          >🌐</button>
          <button
            :class="{ active: bottomPanelVisible === 'solo' }"
            @click="toggleBottomPanel('solo')"
            title="SOLO 模式"
          >🚀</button>
          <button
            :class="{ active: bottomPanelVisible === 'review' }"
            @click="toggleBottomPanel('review')"
            title="代码审查"
          >🔍</button>
          <button
            :class="{ active: bottomPanelVisible === 'search' }"
            @click="toggleBottomPanel('search')"
            title="全局搜索"
          >🔎</button>
          <button
            :class="{ active: bottomPanelVisible === 'agent' }"
            @click="toggleBottomPanel('agent')"
            title="Agent 管理"
          >🤖</button>
          <button
            :class="{ active: bottomPanelVisible === 'skills' }"
            @click="toggleBottomPanel('skills')"
            title="技能"
          >⚡</button>
          <button
            :class="{ active: bottomPanelVisible === 'rules' }"
            @click="toggleBottomPanel('rules')"
            title="规则"
          >📋</button>
          <button
            :class="{ active: bottomPanelVisible === 'memories' }"
            @click="toggleBottomPanel('memories')"
            title="记忆"
          >🧠</button>
          <button
            :class="{ active: bottomPanelVisible === 'mcp' }"
            @click="toggleBottomPanel('mcp')"
            title="MCP 插件"
          >🔌</button>
          <button
            :class="{ active: bottomPanelVisible === 'tasks' }"
            @click="toggleBottomPanel('tasks')"
            title="多任务并行"
          >📋</button>
          <button
            :class="{ active: bottomPanelVisible === 'figma' }"
            @click="toggleBottomPanel('figma')"
            title="Figma 还原"
          >🎨</button>
          <button
            :class="{ active: bottomPanelVisible === 'tools' }"
            @click="toggleBottomPanel('tools')"
            title="高级工具"
          >🛠️</button>
        </div>
        <ChatPanel v-show="activePanel === 'chat'" class="chat" />
      </div>
    </div>

    <!-- 命令面板 -->
    <CommandPalette
      :visible="paletteVisible"
      :mode="paletteMode"
      @close="paletteVisible = false"
      @open-file="onPaletteOpenFile"
      @run-command="onPaletteCommand"
    />
  </div>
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

.sidebar {
  width: 240px;
  flex-shrink: 0;
  border-right: 1px solid var(--border);
}

.center {
  display: flex;
  flex-direction: column;
  flex: 1;
  overflow: hidden;
}

.editor {
  flex: 1;
  overflow: hidden;
}

.bottom-panels {
  height: 240px;
  flex-shrink: 0;
  border-top: 1px solid var(--border);
  background: var(--bg-primary);
}

.right-panel {
  display: flex;
  width: 420px;
  flex-shrink: 0;
  border-left: 1px solid var(--border);
}

.panel-tabs {
  display: flex;
  flex-direction: column;
  width: 40px;
  background: var(--bg-tertiary);
  border-right: 1px solid var(--border);
  padding: 4px 0;
  gap: 2px;
}

.panel-tabs button {
  width: 40px;
  height: 40px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 16px;
  transition: all 0.15s;
}

.panel-tabs button:hover {
  background: rgba(255,255,255,0.06);
  color: var(--text-primary);
}

.panel-tabs button.active {
  background: rgba(233,69,96,0.15);
  color: var(--accent);
  border-left: 3px solid var(--accent);
}

.chat {
  flex: 1;
}
</style>
