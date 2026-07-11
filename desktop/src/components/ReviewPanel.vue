<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

const phase = ref<"idle" | "reviewing" | "done" | "error">("idle");
const status = ref("");
const result = ref("");
const error = ref("");
let unlisten: (() => void) | null = null;

const startReview = async () => {
  phase.value = "reviewing";
  status.value = "正在获取代码变更...";
  result.value = "";
  error.value = "";

  unlisten = await listen<{ event_type: string; data: string }>(
    "review-event",
    (event) => {
      const e = event.payload;
      switch (e.event_type) {
        case "status":
          status.value = e.data;
          break;
        case "result":
          result.value = e.data;
          phase.value = "done";
          break;
        case "done":
          if (phase.value !== "error") phase.value = "done";
          break;
        case "error":
          error.value = e.data;
          phase.value = "error";
          break;
      }
    }
  );

  try {
    await invoke("code_review");
  } catch (e) {
    error.value = String(e);
    phase.value = "error";
  }
};

const reset = () => {
  phase.value = "idle";
  status.value = "";
  result.value = "";
  error.value = "";
};

onMounted(() => {
  if (props.visible) startReview();
});

onBeforeUnmount(() => {
  unlisten?.();
});

watch(
  () => props.visible,
  (v) => {
    if (v && phase.value === "idle") startReview();
  }
);

import { watch } from "vue";

const renderMarkdown = (text: string): string => {
  if (!text) return "";
  let html = text;
  html = html.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, "<pre><code>$2</code></pre>");
  html = html.replace(/`([^`]+)`/g, "<code>$1</code>");
  html = html.replace(/^#### (.+)$/gm, "<h4>$1</h4>");
  html = html.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  html = html.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  html = html.replace(/^# (.+)$/gm, "<h1>$1</h1>");
  html = html.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  html = html.replace(/^[-*] (.+)$/gm, "<li>$1</li>");
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, "<ul>$&</ul>");
  html = html.replace(/^\d+\. (.+)$/gm, "<li>$1</li>");
  html = html.replace(/\n\n/g, "</p><p>");
  return `<p>${html}</p>`;
};
</script>

<template>
  <div class="review-panel" v-show="visible">
    <div class="review-header">
      <span>🔍 代码审查</span>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>

    <div class="review-body">
      <!-- 空闲 -->
      <div v-if="phase === 'idle'" class="idle-state">
        <div class="icon">🔍</div>
        <h3>智能代码审查</h3>
        <p>AI 将审查当前的代码变更（git diff），从正确性、安全性、性能、可读性等维度给出评价。</p>
        <button class="start-btn" @click="startReview">🔍 开始审查</button>
      </div>

      <!-- 审查中 -->
      <div v-else-if="phase === 'reviewing'" class="loading-state">
        <div class="spinner"></div>
        <p>{{ status || 'AI 正在审查...' }}</p>
      </div>

      <!-- 完成 -->
      <div v-else-if="phase === 'done'" class="done-state">
        <div class="result-content" v-html="renderMarkdown(result)"></div>
        <button class="reset-btn" @click="reset">🔄 重新审查</button>
      </div>

      <!-- 错误 -->
      <div v-else-if="phase === 'error'" class="error-state">
        <div class="error-icon">❌</div>
        <pre class="error-detail">{{ error }}</pre>
        <button class="reset-btn" @click="reset">🔄 重试</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.review-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.review-header {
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
  background: none; border: none; color: var(--text-muted);
  cursor: pointer; font-size: 14px;
}
.close-btn:hover { color: var(--accent); }

.review-body { flex: 1; overflow-y: auto; padding: 16px; }

.idle-state {
  display: flex; flex-direction: column; align-items: center;
  gap: 10px; max-width: 500px; margin: 20px auto; text-align: center;
}
.icon { font-size: 48px; }
.idle-state h3 { font-size: 18px; color: var(--text-primary); }
.idle-state p { font-size: 13px; color: var(--text-muted); line-height: 1.6; }

.start-btn {
  margin-top: 8px; padding: 10px 24px;
  background: linear-gradient(135deg, var(--accent), var(--accent-hover));
  color: #fff; border: none; border-radius: 8px; cursor: pointer;
  font-size: 14px; font-weight: 600;
}
.start-btn:hover { transform: translateY(-1px); box-shadow: 0 4px 12px rgba(233,69,96,0.3); }

.loading-state {
  display: flex; flex-direction: column; align-items: center;
  justify-content: center; height: 100%; gap: 12px;
}
.spinner {
  width: 40px; height: 40px; border: 3px solid var(--border);
  border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite;
}
@keyframes spin { to { transform: rotate(360deg); } }
.loading-state p { color: var(--text-muted); font-size: 13px; }

.done-state { max-width: 700px; margin: 0 auto; }
.result-content {
  background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 8px; padding: 16px; font-size: 13px; line-height: 1.7;
}
.result-content :deep(h1) { font-size: 16px; color: #fff; margin: 12px 0 6px; }
.result-content :deep(h2) { font-size: 15px; color: #fff; margin: 10px 0 4px; border-bottom: 1px solid var(--border); padding-bottom: 4px; }
.result-content :deep(h3) { font-size: 14px; color: #fff; margin: 8px 0 4px; }
.result-content :deep(h4) { font-size: 13px; color: #ccc; margin: 6px 0 2px; }
.result-content :deep(p) { margin: 0 0 8px; }
.result-content :deep(strong) { color: #fff; }
.result-content :deep(code) { background: #2a2a5a; padding: 1px 5px; border-radius: 3px; font-size: 12px; }
.result-content :deep(pre) { background: #0a0a1a; padding: 10px; border-radius: 6px; overflow-x: auto; margin: 8px 0; }
.result-content :deep(ul) { padding-left: 18px; margin: 4px 0; }
.result-content :deep(li) { margin: 3px 0; }

.reset-btn {
  margin-top: 12px; padding: 8px 20px; background: var(--bg-tertiary);
  color: var(--text-primary); border: 1px solid var(--border); border-radius: 8px;
  cursor: pointer; font-size: 13px;
}
.reset-btn:hover { border-color: var(--accent); }

.error-state {
  display: flex; flex-direction: column; align-items: center; gap: 10px;
  max-width: 600px; margin: 20px auto;
}
.error-icon { font-size: 48px; }
.error-detail {
  width: 100%; background: rgba(239,68,68,0.08); border: 1px solid rgba(239,68,68,0.2);
  border-radius: 8px; padding: 12px; font-size: 12px; color: #f87171; white-space: pre-wrap;
}
</style>
