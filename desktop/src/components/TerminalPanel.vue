<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Terminal } from "xterm";
import { FitAddon } from "xterm-addon-fit";
import "xterm/css/xterm.css";

const props = defineProps<{ visible: boolean }>();

const container = ref<HTMLElement | null>(null);
let term: Terminal | null = null;
let fitAddon: FitAddon | null = null;
let termId: number | null = null;
let unlisten: (() => void) | null = null;

const initTerminal = async () => {
  if (!container.value || term) return;

  term = new Terminal({
    fontSize: 13,
    fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
    theme: {
      background: "#0a0a1a",
      foreground: "#e0e0e0",
      cursor: "#e94560",
      selectionBackground: "#2a2a5a",
    },
    cursorBlink: true,
  });

  fitAddon = new FitAddon();
  term.loadAddon(fitAddon);
  term.open(container.value);
  fitAddon.fit();

  // 创建终端会话
  try {
    termId = await invoke<number>("terminal_create", { cwd: null });
  } catch (e) {
    term.writeln(`\x1b[31m终端启动失败: ${e}\x1b[0m`);
    return;
  }

  // 监听输出
  unlisten = await listen<{ id: number; data: string }>(
    "terminal-output",
    (event) => {
      if (event.payload.id === termId && term) {
        term.write(event.payload.data);
      }
    }
  );

  // 用户输入 → 后端
  term.onData((data) => {
    if (termId !== null) {
      invoke("terminal_write", { id: termId, data }).catch(() => {});
    }
  });

  // 窗口大小变化
  window.addEventListener("resize", handleResize);
};

const handleResize = () => {
  if (fitAddon && term) {
    fitAddon.fit();
    if (termId !== null && term.cols && term.rows) {
      invoke("terminal_resize", {
        id: termId,
        cols: term.cols,
        rows: term.rows,
      }).catch(() => {});
    }
  }
};

watch(
  () => props.visible,
  (v) => {
    if (v) {
      setTimeout(() => {
        initTerminal();
        handleResize();
      }, 50);
    }
  }
);

onMounted(() => {
  if (props.visible) {
    initTerminal();
  }
});

onBeforeUnmount(() => {
  if (termId !== null) {
    invoke("terminal_kill", { id: termId }).catch(() => {});
  }
  unlisten?.();
  term?.dispose();
  window.removeEventListener("resize", handleResize);
});
</script>

<template>
  <div class="terminal-panel" v-show="visible">
    <div class="terminal-header">
      <span>💻 终端</span>
      <button class="close-btn" @click="$emit('close')">✕</button>
    </div>
    <div ref="container" class="terminal-container"></div>
  </div>
</template>

<style scoped>
.terminal-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: #0a0a1a;
}

.terminal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px 12px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  font-size: 12px;
  font-weight: 600;
}

.close-btn {
  background: none;
  border: none;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 14px;
  padding: 2px 6px;
}

.close-btn:hover {
  color: var(--accent);
}

.terminal-container {
  flex: 1;
  padding: 4px 8px;
  overflow: hidden;
}

.terminal-container :deep(.xterm) {
  height: 100%;
}

.terminal-container :deep(.xterm-viewport) {
  overflow-y: auto;
}
</style>
