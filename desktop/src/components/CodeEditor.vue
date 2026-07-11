<script setup lang="ts">
import { ref, watch, onMounted, onBeforeUnmount, nextTick } from "vue";
import * as monaco from "monaco-editor";
import { invoke } from "@tauri-apps/api/core";

interface Tab {
  id: string;
  path: string;
  name: string;
  content: string;
  dirty: boolean;
  model: monaco.editor.ITextModel | null;
}

const props = defineProps<{
  filePath: string;
  content: string;
}>();

const emit = defineEmits<{
  "update:filePath": [path: string];
}>();

const editorContainer = ref<HTMLElement | null>(null);
const tabs = ref<Tab[]>([]);
const activeTabId = ref<string>("");
let editor: monaco.editor.IStandaloneCodeEditor | null = null;
let completionProvider: monaco.IDisposable | null = null;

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

const getFileIcon = (name: string): string => {
  const ext = name.split(".").pop()?.toLowerCase();
  const icons: Record<string, string> = {
    py: "🐍", rs: "🦀", js: "📜", ts: "📜", vue: "💚",
    html: "🌐", css: "🎨", json: "📋", md: "📝", xml: "📄",
    toml: "⚙️", yaml: "⚙️", yml: "⚙️", sh: "💻", go: "🐹",
  };
  return icons[ext || ""] || "📄";
};

// 打开文件（新 Tab 或切换到已有 Tab）
const openFile = (path: string, content: string) => {
  // 检查是否已打开
  const existing = tabs.value.find((t) => t.path === path);
  if (existing) {
    switchTab(existing.id);
    return;
  }

  // 创建新 Tab
  const name = path.split("/").pop() || path;
  const id = `tab-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  const lang = getLanguage(path);
  const model = monaco.editor.createModel(content, lang);

  const tab: Tab = {
    id,
    path,
    name,
    content,
    dirty: false,
    model,
  };

  // 监听内容变化
  model.onDidChangeContent(() => {
    tab.dirty = model.getValue() !== content;
    tab.content = model.getValue();
  });

  tabs.value.push(tab);
  switchTab(id);
};

// 切换 Tab
const switchTab = (id: string) => {
  const tab = tabs.value.find((t) => t.id === id);
  if (!tab || !editor) return;

  activeTabId.value = id;
  editor.setModel(tab.model);
  emit("update:filePath", tab.path);
};

// 关闭 Tab
const closeTab = (id: string, e: Event) => {
  e.stopPropagation();
  const idx = tabs.value.findIndex((t) => t.id === id);
  if (idx === -1) return;

  const tab = tabs.value[idx];
  if (tab.dirty) {
    if (!confirm(`${tab.name} 有未保存的修改，确定关闭？`)) return;
  }

  tab.model?.dispose();
  tabs.value.splice(idx, 1);

  if (activeTabId.value === id) {
    if (tabs.value.length > 0) {
      // 切换到相邻 Tab
      const newIdx = Math.min(idx, tabs.value.length - 1);
      switchTab(tabs.value[newIdx].id);
    } else {
      activeTabId.value = "";
      editor?.setModel(monaco.editor.createModel("", "plaintext"));
    }
  }
};

// 保存当前 Tab
const saveTab = async () => {
  const tab = tabs.value.find((t) => t.id === activeTabId.value);
  if (!tab) return;
  try {
    await invoke("write_file", { path: tab.path, content: tab.content });
    tab.dirty = false;
    // 更新原始 content 引用
    tab.content = tab.model?.getValue() || tab.content;
  } catch (e) {
    alert(`保存失败: ${e}`);
  }
};

// Ctrl+S 保存
const onKeyDown = (e: KeyboardEvent) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "s") {
    e.preventDefault();
    saveTab();
  }
};

const activeTab = ref<Tab | null>(null);
watch(activeTabId, () => {
  activeTab.value = tabs.value.find((t) => t.id === activeTabId.value) || null;
});

// 防抖补全
let debounceTimer: number | null = null;
let lastRequest = 0;
const DEBOUNCE_MS = 800;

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
    value: "",
    theme: "dtcloud-dark",
    fontSize: 13,
    fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
    lineHeight: 20,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    automaticLayout: true,
    tabSize: 4,
    padding: { top: 12 },
    inlineSuggest: { enabled: true },
  });

  registerInlineCompletion();
  window.addEventListener("keydown", onKeyDown);

  // 如果有初始文件，打开它
  if (props.filePath && props.content) {
    openFile(props.filePath, props.content);
  }
});

const registerInlineCompletion = () => {
  completionProvider?.dispose();
  completionProvider = monaco.languages.registerInlineCompletionsProvider(
    ["python", "rust", "javascript", "typescript", "html", "css", "json", "go", "java", "shell", "xml", "yaml"],
    {
      provideInlineCompletions: async (model, position, _ctx, token) => {
        if (debounceTimer !== null) clearTimeout(debounceTimer);
        const now = Date.now();
        if (now - lastRequest < DEBOUNCE_MS) return { items: [] };

        return new Promise((resolve) => {
          debounceTimer = window.setTimeout(async () => {
            if (token.isCancellationRequested) { resolve({ items: [] }); return; }
            const tab = tabs.value.find((t) => t.id === activeTabId.value);
            if (!tab) { resolve({ items: [] }); return; }

            const offset = model.getOffsetAt(position);
            const fullText = model.getValue();
            const maxContext = 3000;
            const start = Math.max(0, offset - maxContext);
            const end = Math.min(fullText.length, offset + maxContext);
            const prefix = fullText.substring(start, offset);
            const suffix = fullText.substring(offset, end);
            const currentLine = model.getLineContent(position.lineNumber).substring(0, position.column - 1);
            if (currentLine.trim().length < 3) { resolve({ items: [] }); return; }

            try {
              lastRequest = Date.now();
              const result = await invoke<string>("code_completion", {
                filePath: tab.path, prefix, suffix,
                language: getLanguage(tab.path),
              });
              if (token.isCancellationRequested || !result) { resolve({ items: [] }); return; }
              resolve({ items: [{ insertText: result, range: {
                startLineNumber: position.lineNumber, startColumn: position.column,
                endLineNumber: position.lineNumber, endColumn: position.column,
              }}]});
            } catch { resolve({ items: [] }); }
          }, DEBOUNCE_MS);
        });
      },
      freeInlineCompletions: () => { if (debounceTimer) { clearTimeout(debounceTimer); debounceTimer = null; } },
    }
  );
};

// 外部打开文件时
watch(() => props.filePath, (newPath) => {
  if (!newPath || !props.content) return;
  // 检查是否已是活跃 Tab
  const active = tabs.value.find((t) => t.id === activeTabId.value);
  if (active && active.path === newPath) return;
  openFile(newPath, props.content);
});

watch(() => props.content, (newContent) => {
  if (!props.filePath || !newContent) return;
  const existing = tabs.value.find((t) => t.path === props.filePath);
  if (!existing) {
    openFile(props.filePath, newContent);
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  completionProvider?.dispose();
  tabs.value.forEach((t) => t.model?.dispose());
  editor?.dispose();
});

defineExpose({ saveTab });
</script>

<template>
  <div class="editor-container">
    <!-- Tab 栏 -->
    <div class="tab-bar" v-if="tabs.length > 0">
      <div
        v-for="tab in tabs"
        :key="tab.id"
        :class="['tab-item', { active: tab.id === activeTabId, dirty: tab.dirty }]"
        @click="switchTab(tab.id)"
      >
        <span class="tab-icon">{{ getFileIcon(tab.name) }}</span>
        <span class="tab-name">{{ tab.name }}</span>
        <span class="tab-dirty" v-if="tab.dirty">●</span>
        <button class="tab-close" @click="closeTab(tab.id, $event)">✕</button>
      </div>
      <div class="tab-actions">
        <button class="save-btn" v-if="activeTab?.dirty" @click="saveTab" title="保存 (Ctrl+S)">
          💾
        </button>
      </div>
    </div>
    <!-- 空状态 -->
    <div class="empty-state" v-if="tabs.length === 0">
      <div class="empty-icon">📝</div>
      <p>从左侧文件树打开文件开始编辑</p>
      <p class="empty-hint">支持多文件 Tab 切换 · Ctrl+S 保存</p>
    </div>
    <div ref="editorContainer" class="monaco" v-show="tabs.length > 0"></div>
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
  padding: 0 4px;
  overflow-x: auto;
  scrollbar-width: none;
}

.tab-bar::-webkit-scrollbar { display: none; }

.tab-item {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 4px 10px;
  margin-right: 2px;
  background: transparent;
  border-radius: 6px 6px 0 0;
  font-size: 12px;
  color: var(--text-muted);
  cursor: pointer;
  white-space: nowrap;
  border-bottom: 2px solid transparent;
  transition: all 0.15s;
}

.tab-item:hover {
  background: rgba(255,255,255,0.04);
  color: var(--text-primary);
}

.tab-item.active {
  background: var(--bg-primary);
  color: var(--text-primary);
  border-bottom-color: var(--accent);
}

.tab-icon { font-size: 11px; }
.tab-name { max-width: 140px; overflow: hidden; text-overflow: ellipsis; }

.tab-dirty {
  color: var(--accent);
  font-size: 10px;
  margin-left: -2px;
}

.tab-close {
  background: none;
  border: none;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 10px;
  padding: 0 2px;
  border-radius: 3px;
  margin-left: 2px;
}

.tab-close:hover {
  background: rgba(233,69,96,0.2);
  color: var(--accent);
}

.tab-actions {
  margin-left: auto;
  display: flex;
  align-items: center;
  padding-right: 8px;
}

.save-btn {
  background: none;
  border: none;
  color: var(--accent);
  cursor: pointer;
  font-size: 14px;
  padding: 4px;
  border-radius: 4px;
}

.save-btn:hover { background: rgba(233,69,96,0.1); }

.empty-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  color: var(--text-muted);
}

.empty-icon { font-size: 48px; opacity: 0.4; }
.empty-state p { font-size: 14px; }
.empty-hint { font-size: 12px; color: #555; }

.monaco {
  flex: 1;
  overflow: hidden;
}
</style>
