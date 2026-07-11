<script setup lang="ts">
import { ref, watch, onMounted, onBeforeUnmount } from "vue";
import * as monaco from "monaco-editor";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{
  filePath: string;
  content: string;
}>();

const editorContainer = ref<HTMLElement | null>(null);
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

// 防抖：避免每次按键都请求补全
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
    // 内联建议配置
    inlineSuggest: { enabled: true },
    suggestOnTriggerCharacters: true,
    quickSuggestions: { other: true, comments: false, strings: false },
  });

  // 注册内联补全 provider
  registerInlineCompletion();
});

// 注册 Monaco inline completion provider
const registerInlineCompletion = () => {
  // 先释放旧的
  completionProvider?.dispose();

  completionProvider = monaco.languages.registerInlineCompletionsProvider(
    ["python", "rust", "javascript", "typescript", "html", "css", "json", "go", "java", "shell", "xml", "yaml"],
    {
      provideInlineCompletions: async (
        model: monaco.editor.ITextModel,
        position: monaco.Position,
        context: monaco.languages.InlineCompletionContext,
        token: monaco.CancellationToken
      ): Promise<monaco.languages.InlineCompletions> => {
        // 取消之前的防抖
        if (debounceTimer !== null) {
          clearTimeout(debounceTimer);
        }

        // 防抖 + 节流
        const now = Date.now();
        if (now - lastRequest < DEBOUNCE_MS) {
          return { items: [] };
        }

        return new Promise((resolve) => {
          debounceTimer = window.setTimeout(async () => {
            if (token.isCancellationRequested) {
              resolve({ items: [] });
              return;
            }

            const filePath = props.filePath;
            if (!filePath) {
              resolve({ items: [] });
              return;
            }

            // 获取光标前后的代码
            const lineCount = model.getLineCount();
            const offset = model.getOffsetAt(position);
            const fullText = model.getValue();

            // 限制上下文大小（避免请求太大）
            const maxContext = 3000;
            const start = Math.max(0, offset - maxContext);
            const end = Math.min(fullText.length, offset + maxContext);
            const prefix = fullText.substring(start, offset);
            const suffix = fullText.substring(offset, end);

            // 当前行至少要有 3 个字符才触发
            const currentLineUpToCursor = model.getLineContent(position.lineNumber).substring(0, position.column - 1);
            if (currentLineUpToCursor.trim().length < 3) {
              resolve({ items: [] });
              return;
            }

            const language = getLanguage(filePath);

            try {
              lastRequest = Date.now();
              const result = await invoke<string>("code_completion", {
                filePath,
                prefix,
                suffix,
                language,
              });

              if (token.isCancellationRequested || !result) {
                resolve({ items: [] });
                return;
              }

              resolve({
                items: [
                  {
                    insertText: result,
                    range: {
                      startLineNumber: position.lineNumber,
                      startColumn: position.column,
                      endLineNumber: position.lineNumber,
                      endColumn: position.column,
                    },
                  },
                ],
              });
            } catch (e) {
              // 静默失败（补全不应打断用户）
              resolve({ items: [] });
            }
          }, DEBOUNCE_MS);
        });
      },
      freeInlineCompletions: () => {
        if (debounceTimer !== null) {
          clearTimeout(debounceTimer);
          debounceTimer = null;
        }
      },
    }
  );
};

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
  completionProvider?.dispose();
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
