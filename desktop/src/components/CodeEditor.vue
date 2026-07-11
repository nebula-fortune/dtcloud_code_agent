<script setup lang="ts">
import { ref, watch, onMounted, onBeforeUnmount } from "vue";
import * as monaco from "monaco-editor";

const props = defineProps<{
  filePath: string;
  content: string;
}>();

const editorContainer = ref<HTMLElement | null>(null);
let editor: monaco.editor.IStandaloneCodeEditor | null = null;

const getLanguage = (path: string): string => {
  const ext = path.split(".").pop()?.toLowerCase();
  const map: Record<string, string> = {
    rs: "rust", py: "python", js: "javascript", ts: "typescript",
    vue: "html", html: "html", css: "css", json: "json",
    md: "markdown", toml: "ini", xml: "xml", yaml: "yaml",
    yml: "yaml", sh: "shell", go: "go", java: "java",
    c: "c", cpp: "cpp", sql: "sql",
  };
  return map[ext || ""] || "plaintext";
};

onMounted(() => {
  if (!editorContainer.value) return;

  monaco.editor.defineTheme("dtcloud-dark", {
    base: "vs-dark",
    inherit: true,
    rules: [],
    colors: {
      "editor.background": "#0f0f1a",
      "editor.foreground": "#e0e0e0",
      "editorLineNumber.foreground": "#555",
      "editor.selectionBackground": "#2a2a5a",
      "editor.lineHighlightBackground": "#1a1a2e",
      "editorCursor.foreground": "#e94560",
    },
  });

  editor = monaco.editor.create(editorContainer.value, {
    value: props.content || "// 选择文件开始编辑",
    language: getLanguage(props.filePath),
    theme: "dtcloud-dark",
    fontSize: 13,
    fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
    lineHeight: 20,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    automaticLayout: true,
    tabSize: 4,
    padding: { top: 12 },
  });
});

watch(() => props.content, (newContent) => {
  if (editor && newContent !== undefined) {
    editor.setValue(newContent);
  }
});

watch(() => props.filePath, (newPath) => {
  if (editor && newPath) {
    const model = editor.getModel();
    if (model) {
      monaco.editor.setModelLanguage(model, getLanguage(newPath));
    }
  }
});

onBeforeUnmount(() => {
  editor?.dispose();
});
</script>

<template>
  <div class="editor-container">
    <div class="tab-bar" v-if="filePath">
      <span class="tab">
        <span class="file-icon">📄</span>
        <span>{{ filePath.split('/').pop() }}</span>
      </span>
    </div>
    <div ref="editorContainer" class="monaco"></div>
  </div>
</template>

<style scoped>
.editor-container {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.tab-bar {
  display: flex;
  align-items: center;
  height: 36px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  padding: 0 8px;
}

.tab {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 14px;
  background: var(--bg-primary);
  border-radius: 6px 6px 0 0;
  font-size: 13px;
  color: var(--text-primary);
}

.file-icon { font-size: 12px; }

.monaco {
  flex: 1;
  overflow: hidden;
}
</style>
