<script setup lang="ts">
import { ref, computed } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";

type Mode = "build" | "plan";

const props = defineProps<{ mode: Mode }>();
const emit = defineEmits<{
  "toggle-mode": [];
  "toggle-shortcuts": [];
}>();

const appWindow = getCurrentWindow();
const isDark = ref(document.documentElement.getAttribute("data-theme") !== "light");

const minimize = () => appWindow.minimize();
const toggleMaximize = () => appWindow.toggleMaximize();
const close = () => appWindow.close();

const toggleTheme = () => {
  (window as any).toggleTheme();
  isDark.value = !isDark.value;
};

// 项目名（从项目路径提取）
const projectName = ref("");
const loadProjectName = async () => {
  try {
    const cwd = await invoke<string>("get_project_path");
    if (cwd) {
      projectName.value = cwd.split("/").pop() || cwd;
    }
  } catch {}
};
loadProjectName();

const modeLabel = computed(() => (props.mode === "plan" ? "规划" : "执行"));
const modeIcon = computed(() => (props.mode === "plan" ? "🟡" : "🟢"));
</script>

<template>
  <div class="title-bar" data-tauri-drag-region>
    <!-- 左侧：品牌 + 项目名 + 模式 -->
    <div class="title-left">
      <div class="brand">
        <span class="brand-logo">⚡</span>
        <span class="brand-text">DTCloud Code</span>
      </div>
      <div class="divider" v-if="projectName"></div>
      <div class="project-name" v-if="projectName">
        <span>📂 {{ projectName }}</span>
      </div>
      <div class="divider"></div>
      <!-- 模式切换按钮 -->
      <button class="mode-toggle" @click="emit('toggle-mode')" :title="`当前: ${modeLabel}模式 (点击切换)`">
        <span class="mode-dot" :class="mode"></span>
        <span class="mode-label">{{ modeLabel }}</span>
      </button>
    </div>

    <!-- 中间：模型名 -->
    <div class="title-center">
      <span class="model-badge">
        <span class="model-icon">◆</span>
        glm-5.2
      </span>
    </div>

    <!-- 右侧：工具按钮 + 窗口控制 -->
    <div class="title-right">
      <button class="icon-btn" title="快捷键 (Ctrl+Shift+H)" @click="emit('toggle-shortcuts')">⌨️</button>
      <button class="icon-btn" :title="isDark ? '亮色主题' : '暗色主题'" @click="toggleTheme">
        {{ isDark ? "☀️" : "🌙" }}
      </button>
      <div class="window-controls">
        <button class="win-btn" @click="minimize" title="最小化">
          <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 5 H10" stroke="currentColor" stroke-width="1"/></svg>
        </button>
        <button class="win-btn" @click="toggleMaximize" title="最大化">
          <svg width="10" height="10" viewBox="0 0 10 10"><rect x="0.5" y="0.5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1"/></svg>
        </button>
        <button class="win-btn close" @click="close" title="关闭">
          <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 0 L10 10 M10 0 L0 10" stroke="currentColor" stroke-width="1"/></svg>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.title-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: var(--titlebar-h);
  background: var(--bg-overlay);
  border-bottom: 1px solid var(--border);
  user-select: none;
  flex-shrink: 0;
}

.title-left {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding-left: var(--space-3);
}

.brand {
  display: flex;
  align-items: center;
  gap: 6px;
}

.brand-logo {
  font-size: 14px;
}

.brand-text {
  font-size: 12px;
  font-weight: 700;
  color: var(--text-primary);
  letter-spacing: 0.3px;
}

.divider {
  width: 1px;
  height: 16px;
  background: var(--border);
}

.project-name {
  font-size: 12px;
  color: var(--text-secondary);
  font-weight: 500;
}

.mode-toggle {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 3px 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-full);
  background: var(--bg-surface);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 11px;
  font-weight: 600;
  transition: all var(--transition-fast);
}

.mode-toggle:hover {
  border-color: var(--border-focus);
  color: var(--text-primary);
}

.mode-dot {
  width: 8px;
  height: 8px;
  border-radius: var(--radius-full);
  flex-shrink: 0;
}

.mode-dot.build {
  background: var(--mode-build);
  box-shadow: 0 0 4px var(--mode-build);
}

.mode-dot.plan {
  background: var(--mode-plan);
  box-shadow: 0 0 4px var(--mode-plan);
}

.mode-label {
  line-height: 1;
}

.title-center {
  position: absolute;
  left: 50%;
  transform: translateX(-50%);
}

.model-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 10px;
  background: var(--accent-muted);
  color: var(--accent-text);
  border-radius: var(--radius-full);
  font-size: 11px;
  font-weight: 600;
  font-family: var(--font-mono);
}

.model-icon {
  font-size: 9px;
  opacity: 0.8;
}

.title-right {
  display: flex;
  align-items: center;
  gap: 2px;
  padding-right: var(--space-1);
}

.title-right .icon-btn {
  width: 30px;
  height: 26px;
  font-size: 13px;
}

.window-controls {
  display: flex;
  height: 100%;
  margin-left: var(--space-1);
}

.win-btn {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 38px;
  height: 100%;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  transition: background var(--transition-fast);
}

.win-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.win-btn.close:hover {
  background: var(--error);
  color: #fff;
}
</style>
