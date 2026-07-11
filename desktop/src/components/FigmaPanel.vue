<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

const figmaUrl = ref("");
const framework = ref("vue");
const componentOnly = ref(false);
const phase = ref<"idle" | "generating" | "done" | "error">("idle");
const status = ref("");
const result = ref("");
const error = ref("");
let unlisten: (() => void) | null = null;

const generate = async () => {
  if (!figmaUrl.value.trim()) return;
  phase.value = "generating";
  status.value = "正在分析...";
  result.value = "";
  error.value = "";

  unlisten = await listen<{ event_type: string; data: string }>("figma-event", (event) => {
    const e = event.payload;
    switch (e.event_type) {
      case "status": status.value = e.data; break;
      case "result": result.value = e.data; phase.value = "done"; break;
      case "done": if (phase.value !== "error") phase.value = "done"; break;
      case "error": error.value = e.data; phase.value = "error"; break;
    }
  });

  try {
    await invoke("figma_to_code", {
      figmaUrl: figmaUrl.value,
      framework: framework.value,
      componentOnly: componentOnly.value,
    });
  } catch (e) {
    error.value = String(e);
    phase.value = "error";
  }
};

const reset = () => {
  phase.value = "idle";
  result.value = "";
  error.value = "";
  figmaUrl.value = "";
};

const copyResult = () => {
  navigator.clipboard.writeText(result.value);
  alert("✅ 已复制到剪贴板");
};

onMounted(() => {});
onBeforeUnmount(() => { unlisten?.(); });

const renderMarkdown = (text: string): string => {
  let html = text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, "<pre><code>$2</code></pre>");
  html = html.replace(/`([^`]+)`/g, "<code>$1</code>");
  html = html.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  html = html.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  html = html.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  html = html.replace(/\n\n/g, "</p><p>");
  return `<p>${html}</p>`;
};
</script>

<template>
  <div class="figma-panel" v-show="visible">
    <div class="fp-header">
      <span>🎨 Figma 还原</span>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="fp-body">
      <div v-if="phase === 'idle'" class="idle-state">
        <div class="icon">🎨</div>
        <h3>Figma 设计还原</h3>
        <p>粘贴 Figma 设计链接，AI 自动生成代码</p>
        <input v-model="figmaUrl" placeholder="https://www.figma.com/file/..." class="url-input" />
        <div class="options">
          <select v-model="framework" class="fw-select">
            <option value="vue">Vue3</option>
            <option value="react">React</option>
            <option value="html">HTML/CSS</option>
          </select>
          <label class="checkbox">
            <input type="checkbox" v-model="componentOnly" /> 仅组件
          </label>
        </div>
        <button class="gen-btn" @click="generate" :disabled="!figmaUrl.trim()">🚀 生成代码</button>
      </div>

      <div v-else-if="phase === 'generating'" class="loading-state">
        <div class="spinner"></div>
        <p>{{ status || 'AI 正在生成...' }}</p>
      </div>

      <div v-else-if="phase === 'done'" class="done-state">
        <div class="result-header">
          <span>✅ 生成完成</span>
          <button class="copy-btn" @click="copyResult">📋 复制</button>
          <button class="reset-btn" @click="reset">🔄 新设计</button>
        </div>
        <div class="result-content" v-html="renderMarkdown(result)"></div>
      </div>

      <div v-else-if="phase === 'error'" class="error-state">
        <div class="error-icon">❌</div>
        <pre class="error-detail">{{ error }}</pre>
        <button class="reset-btn" @click="reset">🔄 重试</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.figma-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.fp-header { display: flex; align-items: center; justify-content: space-between; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; }
.close-btn:hover { color: var(--accent); }
.fp-body { flex: 1; overflow-y: auto; padding: 16px; }
.idle-state { display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 500px; margin: 20px auto; text-align: center; }
.icon { font-size: 48px; }
.idle-state h3 { font-size: 18px; color: var(--text-primary); }
.idle-state p { font-size: 13px; color: var(--text-muted); }
.url-input { width: 100%; padding: 10px 14px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 8px; color: var(--text-primary); font-size: 13px; outline: none; }
.url-input:focus { border-color: var(--accent); }
.options { display: flex; gap: 12px; align-items: center; width: 100%; }
.fw-select { padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; }
.checkbox { font-size: 12px; color: var(--text-muted); display: flex; align-items: center; gap: 4px; }
.gen-btn { padding: 10px 24px; background: linear-gradient(135deg, var(--accent), var(--accent-hover)); color: #fff; border: none; border-radius: 8px; cursor: pointer; font-size: 14px; font-weight: 600; }
.gen-btn:disabled { opacity: 0.4; cursor: not-allowed; }
.loading-state { display: flex; flex-direction: column; align-items: center; justify-content: center; height: 100%; gap: 12px; }
.spinner { width: 40px; height: 40px; border: 3px solid var(--border); border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
.loading-state p { color: var(--text-muted); font-size: 13px; }
.done-state { max-width: 700px; margin: 0 auto; }
.result-header { display: flex; align-items: center; gap: 8px; margin-bottom: 12px; font-size: 14px; color: var(--success); font-weight: 600; }
.copy-btn, .reset-btn { margin-left: auto; padding: 4px 12px; background: var(--bg-tertiary); color: var(--text-primary); border: 1px solid var(--border); border-radius: 4px; cursor: pointer; font-size: 12px; }
.reset-btn { margin-left: 4px; }
.result-content { background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 8px; padding: 14px; font-size: 13px; line-height: 1.6; }
.result-content :deep(pre) { background: #0a0a1a; padding: 10px; border-radius: 6px; overflow-x: auto; margin: 8px 0; }
.result-content :deep(code) { background: #2a2a5a; padding: 1px 5px; border-radius: 3px; font-size: 12px; }
.result-content :deep(pre code) { background: none; padding: 0; }
.error-state { display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 600px; margin: 20px auto; }
.error-icon { font-size: 48px; }
.error-detail { width: 100%; background: rgba(239,68,68,0.08); border: 1px solid rgba(239,68,68,0.2); border-radius: 8px; padding: 12px; font-size: 12px; color: #f87171; white-space: pre-wrap; }
</style>
