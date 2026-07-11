<script setup lang="ts">
import { ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";

const appWindow = getCurrentWindow();
const isDark = ref(document.documentElement.getAttribute("data-theme") !== "light");

const minimize = () => appWindow.minimize();
const toggleMaximize = () => appWindow.toggleMaximize();
const close = () => appWindow.close();
const toggleTheme = () => {
  (window as any).toggleTheme();
  isDark.value = !isDark.value;
};
</script>

<template>
  <div class="title-bar" data-tauri-drag-region>
    <div class="title">
      <span class="logo">⚡</span>
      <span>DTCloud Code Agent</span>
    </div>
    <div class="controls">
      <button class="ctrl-btn" @click="toggleTheme" title="切换主题">🌓</button>
      <button class="ctrl-btn" @click="minimize" title="最小化">─</button>
      <button class="ctrl-btn" @click="toggleMaximize" title="最大化">▢</button>
      <button class="ctrl-btn close" @click="close" title="关闭">✕</button>
    </div>
  </div>
</template>

<style scoped>
.title-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: 36px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  user-select: none;
  flex-shrink: 0;
}

.title {
  display: flex;
  align-items: center;
  gap: 8px;
  padding-left: 14px;
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.logo {
  color: var(--accent);
  font-size: 16px;
}

.controls {
  display: flex;
  height: 100%;
}

.ctrl-btn {
  width: 46px;
  height: 100%;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 12px;
  transition: background 0.15s;
}

.ctrl-btn:hover {
  background: rgba(255, 255, 255, 0.08);
}

.ctrl-btn.close:hover {
  background: #e94560;
  color: #fff;
}
</style>
